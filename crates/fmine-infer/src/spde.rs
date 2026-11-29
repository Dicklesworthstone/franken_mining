//! 2D Lindgren–Rue–Lindström (2011) SPDE–Matérn($\nu = 1$) Gaussian Markov Random Field
//! precision operators, exact FEM mass/stiffness assembly, matrix-free operators,
//! Jacobi-preconditioned CG, and Perturb-and-Map GMRF samplers (`BD-233`, plan §11.4, `GATE-LODE-P6`).
//! Determinism: DeterministicPerIsa

use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_crs::CrsId;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::sparse::direct::{DirectOrdering, LdltFactor, LdltOptions, SymbolicLdlt};
use fmine_numerics::sparse::{Coo, Csr};

use crate::ad::Real;

/// Upper bound on mesh node count (`4_000_000` allows `2000 x 2000` and `1000 x 1000` `GATE-LODE-P6`
/// runs while refusing hostile allocation sizes).
pub const MAX_MESH_NODES: usize = 4_000_000;

/// Partition tag `"SPDP"` (`0x5350_4450`) for SPDE prior sampling.
const SPDE_PRIOR_PARTITION: u32 = 0x5350_4450;
/// Partition tag `"SPDQ"` (`0x5350_4451`) for SPDE Perturb-and-Map posterior sampling.
const SPDE_POSTERIOR_PARTITION: u32 = 0x5350_4451;

/// Validates that `crs` is a planar metric CRS (`G-CRS-1`, `FMINE-REF-106`).
fn validate_planar_crs(crs: CrsId) -> Result<(), Refusal> {
    match crs {
        CrsId::Wgs84Utm { zone: 1..=60, .. } | CrsId::MineGrid { .. } => Ok(()),
        CrsId::Epsg4326 | CrsId::Wgs84Utm { .. } => Err(Refusal::new(
            RefusalCode::CrsUnregisteredOrIncompatible106,
            format!(
                "SPDE 2D mesh requires a planar metric CRS (UTM 1..=60 or MineGrid), got {crs:?}"
            ),
        )),
    }
}

/// Validates CRS compatibility between two planar spatial objects (`G-CRS-1`).
pub fn check_same_crs(left: CrsId, right: CrsId) -> Result<(), Refusal> {
    if left != right {
        return Err(Refusal::new(
            RefusalCode::CrsUnregisteredOrIncompatible106,
            format!("CRS mismatch: mesh is {left:?} but query/data is {right:?}"),
        ));
    }
    Ok(())
}

/// Regular planar 2D finite-element mesh with exact dual-cell mass lumping and symmetric 5-point
/// homogeneous-Neumann stiffness stencil (`BD-233`, plan §11.4).
///
/// Node `(ix, iy)` has flat index `iy * nx + ix`, coordinates `(origin_x + ix * hx, origin_y + iy * hy)`,
/// and dual-cell rectangle `[max(x0, x - hx/2), min(x_max, x + hx/2)] x [max(y0, y - hy/2), min(y_max, y + hy/2)]`.
/// The dual-cell areas sum identically to `(nx - 1) * (ny - 1) * hx * hy`.
#[derive(Debug, Clone, PartialEq)]
pub struct RegularMesh2D {
    pub crs: CrsId,
    pub origin_x: f64,
    pub origin_y: f64,
    pub nx: usize,
    pub ny: usize,
    pub hx: f64,
    pub hy: f64,
}

impl RegularMesh2D {
    /// Construct and validate a regular 2D planar mesh.
    pub fn new(
        crs: CrsId,
        origin_x: Real,
        origin_y: Real,
        nx: usize,
        ny: usize,
        hx: Real,
        hy: Real,
    ) -> Result<Self, Refusal> {
        validate_planar_crs(crs)?;
        let ox = origin_x.validate()?.get();
        let oy = origin_y.validate()?.get();
        let dx = hx.validate()?.get();
        let dy = hy.validate()?.get();
        if nx < 2 || ny < 2 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("RegularMesh2D requires nx >= 2 and ny >= 2, got {nx}x{ny}"),
            ));
        }
        let n = nx.checked_mul(ny).ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("RegularMesh2D dimensions {nx}x{ny} overflow usize"),
            )
        })?;
        if n > MAX_MESH_NODES {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("RegularMesh2D node count {n} exceeds MAX_MESH_NODES ({MAX_MESH_NODES})"),
            ));
        }
        if dx <= 0.0 || dy <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("RegularMesh2D spacing must be strictly positive, got hx={dx}, hy={dy}"),
            ));
        }
        let x_extent = ox + ((nx - 1) as f64) * dx;
        let y_extent = oy + ((ny - 1) as f64) * dy;
        if !x_extent.is_finite() || !y_extent.is_finite() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "RegularMesh2D domain extents overflow f64",
            ));
        }
        Ok(Self {
            crs,
            origin_x: ox,
            origin_y: oy,
            nx,
            ny,
            hx: dx,
            hy: dy,
        })
    }

    /// Validate an existing [`RegularMesh2D`] (guards against mutated or literal-constructed structs).
    pub fn validate(&self) -> Result<(), Refusal> {
        validate_planar_crs(self.crs)?;
        if !(self.origin_x.is_finite()
            && self.origin_y.is_finite()
            && self.hx.is_finite()
            && self.hy.is_finite()
            && self.hx > 0.0
            && self.hy > 0.0)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "RegularMesh2D requires finite origin and strictly positive finite spacing",
            ));
        }
        if self.nx < 2 || self.ny < 2 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "RegularMesh2D requires nx >= 2 and ny >= 2, got {}x{}",
                    self.nx, self.ny
                ),
            ));
        }
        let n = self.nx.checked_mul(self.ny).ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "RegularMesh2D dimensions {}x{} overflow usize",
                    self.nx, self.ny
                ),
            )
        })?;
        if n > MAX_MESH_NODES {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("RegularMesh2D node count {n} exceeds MAX_MESH_NODES ({MAX_MESH_NODES})"),
            ));
        }
        let x_extent = self.origin_x + ((self.nx - 1) as f64) * self.hx;
        let y_extent = self.origin_y + ((self.ny - 1) as f64) * self.hy;
        if !x_extent.is_finite() || !y_extent.is_finite() || !self.total_area().is_finite() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "RegularMesh2D domain extents or area overflow f64",
            ));
        }
        Ok(())
    }

    /// Total number of mesh vertices `nx * ny`.
    #[must_use]
    pub const fn n_nodes(&self) -> usize {
        self.nx * self.ny
    }

    /// Row-major flat node index for `(ix, iy)`.
    #[must_use]
    pub const fn node_index(&self, ix: usize, iy: usize) -> usize {
        iy * self.nx + ix
    }

    /// Planar coordinates `(x, y)` of vertex `(ix, iy)`.
    #[must_use]
    pub fn node_coord(&self, ix: usize, iy: usize) -> (f64, f64) {
        (
            self.origin_x + (ix as f64) * self.hx,
            self.origin_y + (iy as f64) * self.hy,
        )
    }

    /// Maximum x-coordinate of the mesh domain.
    #[must_use]
    pub fn x_max(&self) -> f64 {
        self.origin_x + ((self.nx - 1) as f64) * self.hx
    }

    /// Maximum y-coordinate of the mesh domain.
    #[must_use]
    pub fn y_max(&self) -> f64 {
        self.origin_y + ((self.ny - 1) as f64) * self.hy
    }

    /// Total planar area of the mesh domain `(nx - 1) * (ny - 1) * hx * hy`.
    #[must_use]
    pub fn total_area(&self) -> f64 {
        ((self.nx - 1) as f64) * ((self.ny - 1) as f64) * self.hx * self.hy
    }

    /// Exact dual-cell mass-lumped area weight $\tilde{C}_{ii} = a_i$ for vertex `(ix, iy)`.
    ///
    /// Interior nodes receive `hx * hy`, edge nodes `0.5 * hx * hy`, and corner nodes `0.25 * hx * hy`.
    #[must_use]
    pub fn node_area(&self, ix: usize, iy: usize) -> f64 {
        let wx = if ix == 0 || ix + 1 == self.nx {
            0.5
        } else {
            1.0
        };
        let wy = if iy == 0 || iy + 1 == self.ny {
            0.5
        } else {
            1.0
        };
        wx * wy * self.hx * self.hy
    }

    /// Minimum dual-cell area weight (achieved at the four corners).
    #[must_use]
    pub fn min_node_area(&self) -> f64 {
        0.25 * self.hx * self.hy
    }

    /// Dual-cell bounding rectangle `(x0, y0, x1, y1)` owned by node `(ix, iy)`.
    #[must_use]
    pub fn node_dual_rect(&self, ix: usize, iy: usize) -> (f64, f64, f64, f64) {
        let (x, y) = self.node_coord(ix, iy);
        let x0 = if ix == 0 { x } else { x - 0.5 * self.hx };
        let x1 = if ix + 1 == self.nx {
            x
        } else {
            x + 0.5 * self.hx
        };
        let y0 = if iy == 0 { y } else { y - 0.5 * self.hy };
        let y1 = if iy + 1 == self.ny {
            y
        } else {
            y + 0.5 * self.hy
        };
        (x0, y0, x1, y1)
    }

    /// Vector of all dual-cell area weights $\tilde{C}_{ii}$ in canonical node order.
    #[must_use]
    pub fn lump_mass_diag(&self) -> Vec<f64> {
        let mut out = Vec::with_capacity(self.n_nodes());
        for iy in 0..self.ny {
            let wy = if iy == 0 || iy + 1 == self.ny {
                0.5
            } else {
                1.0
            };
            for ix in 0..self.nx {
                let wx = if ix == 0 || ix + 1 == self.nx {
                    0.5
                } else {
                    1.0
                };
                out.push(wx * wy * self.hx * self.hy);
            }
        }
        out
    }

    /// Canonical BLAKE3 mesh fingerprint binding CRS, origin, counts, and spacings.
    #[must_use]
    pub fn digest(&self) -> Digest32 {
        let mut enc = Encoder::new_frame(*b"MSH2", 1);
        match self.crs {
            CrsId::Epsg4326 => {
                enc.put_u8(0);
            }
            CrsId::Wgs84Utm { zone, north } => {
                enc.put_u8(1);
                enc.put_u8(zone);
                enc.put_u8(u8::from(north));
            }
            CrsId::MineGrid { grid_code } => {
                enc.put_u8(2);
                enc.put_u32(grid_code);
            }
        }
        enc.put_u64(canon_f64_bits(self.origin_x));
        enc.put_u64(canon_f64_bits(self.origin_y));
        enc.put_u64(self.nx as u64);
        enc.put_u64(self.ny as u64);
        enc.put_u64(canon_f64_bits(self.hx));
        enc.put_u64(canon_f64_bits(self.hy));
        blake3_hash(&enc.finish())
    }

    /// Horizontal stiffness edge weight for the edge `(ix, iy) -- (ix + 1, iy)`.
    #[inline]
    fn horiz_edge_weight(&self, iy: usize) -> f64 {
        let scale = if iy == 0 || iy + 1 == self.ny {
            0.5
        } else {
            1.0
        };
        scale * (self.hy / self.hx)
    }

    /// Vertical stiffness edge weight for the edge `(ix, iy) -- (ix, iy + 1)`.
    #[inline]
    fn vert_edge_weight(&self, ix: usize) -> f64 {
        let scale = if ix == 0 || ix + 1 == self.nx {
            0.5
        } else {
            1.0
        };
        scale * (self.hx / self.hy)
    }

    /// Returns the up-to-5 nonzero `(col, val)` entries of row `(ix, iy)` of
    /// $K = \kappa^2 \tilde{C} + G$ in strictly ascending column order.
    #[inline]
    fn k_row_entries(&self, ix: usize, iy: usize, kappa_sq: f64) -> ([usize; 5], [f64; 5], usize) {
        let mut cols = [0usize; 5];
        let mut vals = [0.0f64; 5];
        let mut len = 0usize;
        let idx = self.node_index(ix, iy);
        let mut diag = kappa_sq * self.node_area(ix, iy);

        if iy > 0 {
            let w = self.vert_edge_weight(ix);
            diag += w;
            cols[len] = idx - self.nx;
            vals[len] = -w;
            len += 1;
        }
        if ix > 0 {
            let w = self.horiz_edge_weight(iy);
            diag += w;
            cols[len] = idx - 1;
            vals[len] = -w;
            len += 1;
        }
        let diag_slot = len;
        cols[len] = idx;
        vals[len] = 0.0;
        len += 1;

        if ix + 1 < self.nx {
            let w = self.horiz_edge_weight(iy);
            diag += w;
            cols[len] = idx + 1;
            vals[len] = -w;
            len += 1;
        }
        if iy + 1 < self.ny {
            let w = self.vert_edge_weight(ix);
            diag += w;
            cols[len] = idx + self.nx;
            vals[len] = -w;
            len += 1;
        }
        vals[diag_slot] = diag;
        (cols, vals, len)
    }

    /// Computes exact `(node_idx, overlap_area)` pairs for all mesh nodes whose dual cell overlaps
    /// `polygon`. Uses AABB index clipping so querying a sub-region on a $10^6$-node mesh visits
    /// only nodes inside the polygon's bounding box (`GATE-LODE-P6`).
    pub fn polygon_node_weights(&self, polygon: &Polygon2D) -> Result<Vec<(usize, f64)>, Refusal> {
        self.validate()?;
        polygon.validate()?;
        check_same_crs(self.crs, polygon.crs())?;
        let (bx0, by0, bx1, by1) = polygon.aabb();
        let x_dom0 = self.origin_x;
        let x_dom1 = self.x_max();
        let y_dom0 = self.origin_y;
        let y_dom1 = self.y_max();
        if bx1 <= x_dom0 || bx0 >= x_dom1 || by1 <= y_dom0 || by0 >= y_dom1 {
            return Ok(Vec::new());
        }

        // Convert AABB bounds to inclusive node index ranges whose dual cells can intersect AABB.
        let ix_min = if bx0 <= x_dom0 {
            0
        } else {
            let f = ((bx0 - x_dom0) / self.hx - 0.5).floor();
            if f <= 0.0 {
                0
            } else {
                (f as usize).min(self.nx - 1)
            }
        };
        let ix_max = if bx1 >= x_dom1 {
            self.nx - 1
        } else {
            let f = ((bx1 - x_dom0) / self.hx + 0.5).ceil();
            if f <= 0.0 {
                0
            } else {
                (f as usize).min(self.nx - 1)
            }
        };
        let iy_min = if by0 <= y_dom0 {
            0
        } else {
            let f = ((by0 - y_dom0) / self.hy - 0.5).floor();
            if f <= 0.0 {
                0
            } else {
                (f as usize).min(self.ny - 1)
            }
        };
        let iy_max = if by1 >= y_dom1 {
            self.ny - 1
        } else {
            let f = ((by1 - y_dom0) / self.hy + 0.5).ceil();
            if f <= 0.0 {
                0
            } else {
                (f as usize).min(self.ny - 1)
            }
        };

        let mut out = Vec::new();
        match polygon {
            Polygon2D::Rect {
                x_min,
                y_min,
                x_max,
                y_max,
                ..
            } => {
                for iy in iy_min..=iy_max {
                    let y = self.origin_y + (iy as f64) * self.hy;
                    let cy0 = if iy == 0 { y } else { y - 0.5 * self.hy };
                    let cy1 = if iy + 1 == self.ny {
                        y
                    } else {
                        y + 0.5 * self.hy
                    };
                    let dy = cy1.min(*y_max) - cy0.max(*y_min);
                    if dy <= 0.0 {
                        continue;
                    }
                    for ix in ix_min..=ix_max {
                        let x = self.origin_x + (ix as f64) * self.hx;
                        let cx0 = if ix == 0 { x } else { x - 0.5 * self.hx };
                        let cx1 = if ix + 1 == self.nx {
                            x
                        } else {
                            x + 0.5 * self.hx
                        };
                        let dx = cx1.min(*x_max) - cx0.max(*x_min);
                        if dx > 0.0 {
                            out.push((self.node_index(ix, iy), dx * dy));
                        }
                    }
                }
            }
            Polygon2D::Simple { vertices, .. } => {
                for iy in iy_min..=iy_max {
                    for ix in ix_min..=ix_max {
                        let (cx0, cy0, cx1, cy1) = self.node_dual_rect(ix, iy);
                        let area = simple_polygon_rect_overlap(vertices, cx0, cy0, cx1, cy1);
                        if area > 0.0 {
                            out.push((self.node_index(ix, iy), area));
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Planar 2D query polygon bound to a [`CrsId`] (`G-CRS-1`, `PO-LODE-3`, `GATE-LODE-P6`).
#[derive(Debug, Clone, PartialEq)]
pub enum Polygon2D {
    /// Axis-aligned rectangle `[x_min, x_max] x [y_min, y_max]` (exact analytical dual-cell clipping).
    Rect {
        crs: CrsId,
        x_min: f64,
        y_min: f64,
        x_max: f64,
        y_max: f64,
    },
    /// General simple closed polygon with `>= 3` planar vertices in ring order.
    Simple {
        crs: CrsId,
        vertices: Vec<(f64, f64)>,
    },
}

impl Polygon2D {
    /// Construct a validated axis-aligned planar query rectangle.
    pub fn rect(
        crs: CrsId,
        x_min: Real,
        y_min: Real,
        x_max: Real,
        y_max: Real,
    ) -> Result<Self, Refusal> {
        let p = Self::Rect {
            crs,
            x_min: x_min.validate()?.get(),
            y_min: y_min.validate()?.get(),
            x_max: x_max.validate()?.get(),
            y_max: y_max.validate()?.get(),
        };
        p.validate()?;
        Ok(p)
    }

    /// Construct a validated general simple planar polygon from vertex pairs.
    pub fn simple(crs: CrsId, vertices: Vec<(f64, f64)>) -> Result<Self, Refusal> {
        let p = Self::Simple { crs, vertices };
        p.validate()?;
        Ok(p)
    }

    /// CRS identifier of this polygon.
    #[must_use]
    pub const fn crs(&self) -> CrsId {
        match self {
            Self::Rect { crs, .. } | Self::Simple { crs, .. } => *crs,
        }
    }

    /// Validate CRS, finite vertices, and strictly positive area.
    pub fn validate(&self) -> Result<(), Refusal> {
        validate_planar_crs(self.crs())?;
        match self {
            Self::Rect {
                x_min,
                y_min,
                x_max,
                y_max,
                ..
            } => {
                if !(x_min.is_finite()
                    && y_min.is_finite()
                    && x_max.is_finite()
                    && y_max.is_finite()
                    && x_max > x_min
                    && y_max > y_min)
                {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        "Polygon2D::Rect requires finite x_min < x_max and y_min < y_max",
                    ));
                }
            }
            Self::Simple { vertices, .. } => {
                if vertices.len() < 3 {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        "Polygon2D::Simple requires at least 3 vertices",
                    ));
                }
                for &(x, y) in vertices {
                    if !x.is_finite() || !y.is_finite() {
                        return Err(Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            "Polygon2D::Simple contains non-finite vertex coordinate",
                        ));
                    }
                }
                let area = polygon_signed_area(vertices).abs();
                if !area.is_finite() || area <= 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        "Polygon2D::Simple has zero or non-finite area",
                    ));
                }
            }
        }
        Ok(())
    }

    /// Axis-aligned bounding box `(x_min, y_min, x_max, y_max)`.
    #[must_use]
    pub fn aabb(&self) -> (f64, f64, f64, f64) {
        match self {
            Self::Rect {
                x_min,
                y_min,
                x_max,
                y_max,
                ..
            } => (*x_min, *y_min, *x_max, *y_max),
            Self::Simple { vertices, .. } => {
                let mut x0 = f64::INFINITY;
                let mut y0 = f64::INFINITY;
                let mut x1 = f64::NEG_INFINITY;
                let mut y1 = f64::NEG_INFINITY;
                for &(x, y) in vertices {
                    if x < x0 {
                        x0 = x;
                    }
                    if x > x1 {
                        x1 = x;
                    }
                    if y < y0 {
                        y0 = y;
                    }
                    if y > y1 {
                        y1 = y;
                    }
                }
                (x0, y0, x1, y1)
            }
        }
    }
}

fn polygon_signed_area(verts: &[(f64, f64)]) -> f64 {
    let n = verts.len();
    let mut sum = 0.0;
    for i in 0..n {
        let (x0, y0) = verts[i];
        let (x1, y1) = verts[(i + 1) % n];
        sum += x0 * y1 - x1 * y0;
    }
    0.5 * sum
}

fn point_in_simple_polygon(verts: &[(f64, f64)], px: f64, py: f64) -> bool {
    let n = verts.len();
    let mut inside = false;
    for i in 0..n {
        let (x0, y0) = verts[i];
        let (x1, y1) = verts[(i + 1) % n];
        let crosses = (y0 > py) != (y1 > py);
        if crosses {
            let x_int = x0 + (py - y0) * (x1 - x0) / (y1 - y0);
            if px < x_int {
                inside = !inside;
            }
        }
    }
    inside
}

/// Checks whether segment `(a, b)` intersects axis-aligned box `rect = (x0, y0, x1, y1)`.
fn segment_intersects_rect(a: (f64, f64), b: (f64, f64), rect: (f64, f64, f64, f64)) -> bool {
    let (ax, ay) = a;
    let (bx, by) = b;
    let (x0, y0, x1, y1) = rect;
    if ax.max(bx) < x0 || ax.min(bx) > x1 || ay.max(by) < y0 || ay.min(by) > y1 {
        return false;
    }
    // Liang–Barsky clipping test on t in [0, 1].
    let dx = bx - ax;
    let dy = by - ay;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    let edges = [(-dx, ax - x0), (dx, x1 - ax), (-dy, ay - y0), (dy, y1 - ay)];
    for (p, q) in edges {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return false;
                }
                if t > t0 {
                    t0 = t;
                }
            } else {
                if t < t0 {
                    return false;
                }
                if t < t1 {
                    t1 = t;
                }
            }
        }
    }
    t0 <= t1
}

/// Overlap area between a simple polygon and a dual-cell rectangle `[x0, x1] x [y0, y1]`.
/// Strictly interior cells return exact `(x1 - x0) * (y1 - y0)` in O(edges); strictly exterior
/// cells return `0.0`; only boundary-straddling cells use deterministic 8×8 midpoint sub-quadrature.
fn simple_polygon_rect_overlap(verts: &[(f64, f64)], x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
    let n = verts.len();
    let mut edge_hits = false;
    for i in 0..n {
        let (ax, ay) = verts[i];
        let (bx, by) = verts[(i + 1) % n];
        if segment_intersects_rect((ax, ay), (bx, by), (x0, y0, x1, y1)) {
            edge_hits = true;
            break;
        }
    }
    let full = (x1 - x0) * (y1 - y0);
    if !edge_hits {
        let mx = 0.5 * (x0 + x1);
        let my = 0.5 * (y0 + y1);
        return if point_in_simple_polygon(verts, mx, my) {
            full
        } else {
            0.0
        };
    }
    const SUB: usize = 8;
    let dx = (x1 - x0) / (SUB as f64);
    let dy = (y1 - y0) / (SUB as f64);
    let mut hits = 0usize;
    for sy in 0..SUB {
        let py = y0 + ((sy as f64) + 0.5) * dy;
        for sx in 0..SUB {
            let px = x0 + ((sx as f64) + 0.5) * dx;
            if point_in_simple_polygon(verts, px, py) {
                hits += 1;
            }
        }
    }
    full * (hits as f64) / ((SUB * SUB) as f64)
}

/// Stationary 2D Matérn($\nu = 1$, $\alpha = 2$) SPDE hyperparameters (`BD-233`, plan §11.4).
///
/// Follows Lindgren, Rue & Lindström (JRSS-B 2011):
/// - $\kappa = \sqrt{8} / \rho$ (empirical range $\rho$ where correlation $\approx 0.13$),
/// - $\tau^2 = \frac{1}{4 \pi \kappa^2 \sigma^2} = \frac{\rho^2}{32 \pi \sigma^2}$,
/// - $K = \kappa^2 \tilde{C} + G$,
/// - $Q = \tau^2 K \tilde{C}^{-1} K$.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpdeParams {
    /// Practical spatial correlation range $\rho > 0$ (meters).
    pub range_m: f64,
    /// Marginal standard deviation $\sigma > 0$ of the latent log-intensity field $w(s)$.
    pub marginal_sd: f64,
}

impl SpdeParams {
    /// Validate and construct Matérn($\nu = 1$) SPDE hyperparameters.
    pub fn new(range_m: Real, marginal_sd: Real) -> Result<Self, Refusal> {
        let rho = range_m.validate()?.get();
        let sd = marginal_sd.validate()?.get();
        if rho <= 0.0 || sd <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("SPDE range_m ({rho}) and marginal_sd ({sd}) must be strictly positive"),
            ));
        }
        let params = Self {
            range_m: rho,
            marginal_sd: sd,
        };
        let k = params.kappa();
        let t2 = params.tau_sq();
        if !k.is_finite() || !t2.is_finite() || k <= 0.0 || t2 <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "SPDE derived (kappa, tau^2) overflowed or underflowed f64",
            ));
        }
        Ok(params)
    }

    /// Validate an existing [`SpdeParams`] (guards against struct-literal bypass of `new`).
    pub fn validate(&self) -> Result<(), Refusal> {
        if !(self.range_m.is_finite()
            && self.marginal_sd.is_finite()
            && self.range_m > 0.0
            && self.marginal_sd > 0.0)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "SPDE range_m ({}) and marginal_sd ({}) must be finite and strictly positive",
                    self.range_m, self.marginal_sd
                ),
            ));
        }
        let k = self.kappa();
        let t2 = self.tau_sq();
        if !k.is_finite() || !t2.is_finite() || k <= 0.0 || t2 <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "SPDE derived (kappa, tau^2) overflowed or underflowed f64",
            ));
        }
        Ok(())
    }

    /// Spatial inverse-range scale $\kappa = \sqrt{8} / \rho$.
    #[must_use]
    pub fn kappa(&self) -> f64 {
        det::sqrt(8.0) / self.range_m
    }

    /// Precision scaling factor $\tau^2 = \frac{1}{4 \pi \kappa^2 \sigma^2} = \frac{\rho^2}{32 \pi \sigma^2}$.
    #[must_use]
    pub fn tau_sq(&self) -> f64 {
        (self.range_m * self.range_m)
            / (32.0 * core::f64::consts::PI * self.marginal_sd * self.marginal_sd)
    }

    /// Positive square root $\tau = \sqrt{\tau^2}$.
    #[must_use]
    pub fn tau(&self) -> f64 {
        det::sqrt(self.tau_sq())
    }

    /// Analytic spectral lower bound $\lambda_{\min}(Q) \ge \tau^2 \kappa^4 \min_i \tilde{C}_{ii} > 0$.
    ///
    /// Proof: $Q = \tau^2(\kappa^4 \tilde{C} + 2\kappa^2 G + G \tilde{C}^{-1} G)$ with $G \succeq 0$
    /// and $G \tilde{C}^{-1} G \succeq 0$.
    #[must_use]
    pub fn spectral_lower_bound(&self, mesh: &RegularMesh2D) -> f64 {
        let k = self.kappa();
        let k4 = (k * k) * (k * k);
        self.tau_sq() * k4 * mesh.min_node_area()
    }
}

/// Assemble the strictly SPD 5-point operator $K = \kappa^2 \tilde{C} + G$ as canonical CSR.
pub fn assemble_k_csr(mesh: &RegularMesh2D, params: &SpdeParams) -> Result<Csr, Refusal> {
    mesh.validate()?;
    params.validate()?;
    let n = mesh.n_nodes();
    let kappa = params.kappa();
    let kappa_sq = kappa * kappa;
    let mut coo = Coo::new(n, n).map_err(|e| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("SPDE K COO allocation failed: {e}"),
        )
    })?;
    for iy in 0..mesh.ny {
        for ix in 0..mesh.nx {
            let row = mesh.node_index(ix, iy);
            let (cols, vals, len) = mesh.k_row_entries(ix, iy, kappa_sq);
            for slot in 0..len {
                coo.push(row, cols[slot], vals[slot]).map_err(|e| {
                    Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!("SPDE K COO push failed: {e}"),
                    )
                })?;
            }
        }
    }
    Ok(coo.assemble())
}

/// Assemble the strictly SPD 13-point Matérn($\nu = 1$) precision matrix
/// $Q = \tau^2 K \tilde{C}^{-1} K$ plus an optional non-negative diagonal vector `diag_add`
/// (such as the Cox Poisson Hessian diagonal $d_i = a_i \pi_i \exp(\eta_i) \ge 0$).
///
/// The sparsity pattern depends ONLY on `mesh` (never on `diag_add`), enabling a single
/// [`SymbolicLdlt::analyze`] to be reused across all Newton iterations (`PO-LODE-4`).
pub fn assemble_q_plus_diag_csr(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    diag_add: Option<&[f64]>,
) -> Result<Csr, Refusal> {
    mesh.validate()?;
    params.validate()?;
    let n = mesh.n_nodes();
    if let Some(d) = diag_add {
        if d.len() != n {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("diag_add length {} != mesh.n_nodes() {n}", d.len()),
            ));
        }
        if let Some((idx, &val)) = d
            .iter()
            .enumerate()
            .find(|(_, v)| !v.is_finite() || **v < 0.0)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("diag_add[{idx}] = {val} must be finite and non-negative"),
            ));
        }
    }
    let kappa = params.kappa();
    let kappa_sq = kappa * kappa;
    let tau_sq = params.tau_sq();
    let mut coo = Coo::new(n, n).map_err(|e| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("SPDE Q COO allocation failed: {e}"),
        )
    })?;
    // Q = tau^2 * sum_j (1 / C_jj) * K[:, j] * K[j, :]
    // Since K is symmetric, column j equals row j.
    for iy in 0..mesh.ny {
        for ix in 0..mesh.nx {
            let inv_area = tau_sq / mesh.node_area(ix, iy);
            let (cols, vals, len) = mesh.k_row_entries(ix, iy, kappa_sq);
            for a in 0..len {
                let row = cols[a];
                let scale = inv_area * vals[a];
                for b in 0..len {
                    coo.push(row, cols[b], scale * vals[b]).map_err(|e| {
                        Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            format!("SPDE Q COO push failed: {e}"),
                        )
                    })?;
                }
            }
        }
    }
    if let Some(d) = diag_add {
        for (i, &di) in d.iter().enumerate() {
            if di != 0.0 {
                coo.push(i, i, di).map_err(|e| {
                    Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!("SPDE H diag push failed: {e}"),
                    )
                })?;
            }
        }
    }
    Ok(coo.assemble())
}

/// Matrix-free application `out = K * x` in $O(N)$ time and zero auxiliary allocations.
pub fn apply_k_matrix_free(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    x: &[f64],
    out: &mut [f64],
) -> Result<(), Refusal> {
    mesh.validate()?;
    params.validate()?;
    let n = mesh.n_nodes();
    if x.len() != n || out.len() != n {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "apply_k_matrix_free length mismatch: x={}, out={}, n={n}",
                x.len(),
                out.len()
            ),
        ));
    }
    let kappa = params.kappa();
    let kappa_sq = kappa * kappa;
    let nx = mesh.nx;
    let ny = mesh.ny;
    let hx = mesh.hx;
    let hy = mesh.hy;
    let cell_area = hx * hy;
    let hy_over_hx = hy / hx;
    let hx_over_hy = hx / hy;

    for iy in 0..ny {
        let y_bdy = iy == 0 || iy + 1 == ny;
        let wy = if y_bdy { 0.5 } else { 1.0 };
        let w_horiz = wy * hy_over_hx;
        let row_base = iy * nx;
        for ix in 0..nx {
            let x_bdy = ix == 0 || ix + 1 == nx;
            let wx = if x_bdy { 0.5 } else { 1.0 };
            let w_vert = wx * hx_over_hy;
            let idx = row_base + ix;
            let xc = x[idx];
            let mut acc = (kappa_sq * wx * wy * cell_area) * xc;
            if iy > 0 {
                acc += w_vert * (xc - x[idx - nx]);
            }
            if ix > 0 {
                acc += w_horiz * (xc - x[idx - 1]);
            }
            if ix + 1 < nx {
                acc += w_horiz * (xc - x[idx + 1]);
            }
            if iy + 1 < ny {
                acc += w_vert * (xc - x[idx + nx]);
            }
            out[idx] = acc;
        }
    }
    Ok(())
}

/// Matrix-free application `out = Q * x = tau^2 * K * (C^{-1} * (K * x))` using caller-supplied
/// scratch buffer `tmp` of length `mesh.n_nodes()`.
pub fn apply_q_matrix_free(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    x: &[f64],
    tmp: &mut [f64],
    out: &mut [f64],
) -> Result<(), Refusal> {
    mesh.validate()?;
    params.validate()?;
    let n = mesh.n_nodes();
    if x.len() != n || tmp.len() != n || out.len() != n {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "apply_q_matrix_free slice length mismatch",
        ));
    }
    apply_k_matrix_free(mesh, params, x, tmp)?;
    let tau_sq = params.tau_sq();
    let nx = mesh.nx;
    let ny = mesh.ny;
    let cell_area = mesh.hx * mesh.hy;
    for iy in 0..ny {
        let wy = if iy == 0 || iy + 1 == ny { 0.5 } else { 1.0 };
        let row_base = iy * nx;
        for ix in 0..nx {
            let wx = if ix == 0 || ix + 1 == nx { 0.5 } else { 1.0 };
            let idx = row_base + ix;
            tmp[idx] *= tau_sq / (wx * wy * cell_area);
        }
    }
    apply_k_matrix_free(mesh, params, tmp, out)
}

/// Exact non-negative quadratic form $\frac{1}{2} w^T Q w = \frac{1}{2} \tau^2 \sum_i \frac{(K w)_i^2}{\tilde{C}_{ii}}$
/// in ONE $O(N)$ matrix-free pass of $K w$ (avoids cancellation and guarantees $\ge 0$).
pub fn half_quadratic_form_q(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    w: &[f64],
    tmp: &mut [f64],
) -> Result<f64, Refusal> {
    mesh.validate()?;
    params.validate()?;
    apply_k_matrix_free(mesh, params, w, tmp)?;
    let tau_sq = params.tau_sq();
    let nx = mesh.nx;
    let ny = mesh.ny;
    let cell_area = mesh.hx * mesh.hy;
    let mut sum = 0.0_f64;
    for iy in 0..ny {
        let wy = if iy == 0 || iy + 1 == ny { 0.5 } else { 1.0 };
        let row_base = iy * nx;
        for ix in 0..nx {
            let wx = if ix == 0 || ix + 1 == nx { 0.5 } else { 1.0 };
            let val = tmp[row_base + ix];
            sum += (val * val) / (wx * wy * cell_area);
        }
    }
    let res = 0.5 * tau_sq * sum;
    if !res.is_finite() {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "SPDE quadratic form overflowed to non-finite value",
        ));
    }
    Ok(res)
}

/// Exact diagonal entries $Q_{ii} = \tau^2 \sum_{j \in \mathcal{N}_5(i)} K_{ij}^2 / \tilde{C}_{jj}$
/// in $O(N)$ time without assembling $Q$, used as the exact Jacobi preconditioner for Newton–PCG.
#[must_use]
pub fn diag_q_exact(mesh: &RegularMesh2D, params: &SpdeParams) -> Vec<f64> {
    let n = mesh.n_nodes();
    let kappa = params.kappa();
    let kappa_sq = kappa * kappa;
    let tau_sq = params.tau_sq();
    let mut diag = vec![0.0_f64; n];
    for iy in 0..mesh.ny {
        for ix in 0..mesh.nx {
            let inv_area = tau_sq / mesh.node_area(ix, iy);
            let (cols, vals, len) = mesh.k_row_entries(ix, iy, kappa_sq);
            for slot in 0..len {
                let v = vals[slot];
                diag[cols[slot]] += inv_area * v * v;
            }
        }
    }
    diag
}

/// Solution telemetry returned by [`solve_hessian_pcg`] and [`solve_k_pcg`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PcgStats {
    pub iterations: usize,
    pub rel_residual: f64,
}

/// Matrix-free Jacobi-preconditioned Conjugate Gradient solver for
/// $(Q + \text{diag}(d)) x = b$ (`d_i >= 0`, guaranteed strictly SPD).
///
/// Refuses non-convergence, non-finite vectors, or non-positive curvature with `FMINE-REF-207`.
pub fn solve_hessian_pcg(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    diag_add: &[f64],
    q_diag: &[f64],
    rhs: &[f64],
    rel_tol: Real,
    max_iters: usize,
) -> Result<(Vec<f64>, PcgStats), Refusal> {
    mesh.validate()?;
    params.validate()?;
    let n = mesh.n_nodes();
    let tol = rel_tol.validate()?.get();
    if tol <= 0.0 || max_iters == 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "PCG requires rel_tol > 0 and max_iters >= 1",
        ));
    }
    if diag_add.len() != n || q_diag.len() != n || rhs.len() != n {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "solve_hessian_pcg vector length mismatch",
        ));
    }
    if rhs.iter().any(|v| !v.is_finite()) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "solve_hessian_pcg received non-finite rhs",
        ));
    }
    let rhs_norm = det::sqrt(dot(rhs, rhs));
    if !rhs_norm.is_finite() {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "solve_hessian_pcg rhs L2 norm overflowed f64",
        ));
    }
    if rhs_norm == 0.0 {
        return Ok((
            vec![0.0; n],
            PcgStats {
                iterations: 0,
                rel_residual: 0.0,
            },
        ));
    }

    let mut inv_m = Vec::with_capacity(n);
    for i in 0..n {
        let mi = q_diag[i] + diag_add[i];
        if !mi.is_finite() || mi <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("non-positive Hessian Jacobi diagonal at node {i}: {mi}"),
            ));
        }
        inv_m.push(1.0 / mi);
    }

    let mut x = vec![0.0_f64; n];
    let mut r = rhs.to_vec();
    let mut z = vec![0.0_f64; n];
    for i in 0..n {
        z[i] = inv_m[i] * r[i];
    }
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    if !rz.is_finite() || rz <= 0.0 {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "PCG initial preconditioned inner product non-positive or non-finite",
        ));
    }
    let mut ap = vec![0.0_f64; n];
    let mut tmp = vec![0.0_f64; n];

    for iter in 1..=max_iters {
        apply_q_matrix_free(mesh, params, &p, &mut tmp, &mut ap)?;
        for i in 0..n {
            ap[i] += diag_add[i] * p[i];
        }
        let pap = dot(&p, &ap);
        if !pap.is_finite() || pap <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("PCG curvature p^T H p = {pap} non-positive at iter {iter}"),
            ));
        }
        let alpha = rz / pap;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        let r_norm = det::sqrt(dot(&r, &r));
        let rel = r_norm / rhs_norm;
        if !rel.is_finite() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("PCG residual became non-finite at iter {iter}"),
            ));
        }
        if rel <= tol {
            return Ok((
                x,
                PcgStats {
                    iterations: iter,
                    rel_residual: rel,
                },
            ));
        }
        for i in 0..n {
            z[i] = inv_m[i] * r[i];
        }
        let rz_new = dot(&r, &z);
        if !rz_new.is_finite() || rz_new <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("PCG preconditioned inner product failed at iter {iter}"),
            ));
        }
        let beta = rz_new / rz;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
        rz = rz_new;
    }

    let final_rel = det::sqrt(dot(&r, &r)) / rhs_norm;
    Err(Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        format!(
            "solve_hessian_pcg failed to reach rel_tol={tol:.3e} in {max_iters} iters (final rel={final_rel:.3e})"
        ),
    ))
}

/// Matrix-free Jacobi-preconditioned CG solver for the 5-point SPD M-matrix $K x = b$.
pub fn solve_k_pcg(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    rhs: &[f64],
    rel_tol: Real,
    max_iters: usize,
) -> Result<(Vec<f64>, PcgStats), Refusal> {
    mesh.validate()?;
    params.validate()?;
    let n = mesh.n_nodes();
    let tol = rel_tol.validate()?.get();
    if tol <= 0.0 || max_iters == 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "PCG requires rel_tol > 0 and max_iters >= 1",
        ));
    }
    if rhs.len() != n || rhs.iter().any(|v| !v.is_finite()) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "solve_k_pcg rhs length mismatch or non-finite entry",
        ));
    }
    let rhs_norm = det::sqrt(dot(rhs, rhs));
    if !rhs_norm.is_finite() {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "solve_k_pcg rhs L2 norm overflowed f64",
        ));
    }
    if rhs_norm == 0.0 {
        return Ok((
            vec![0.0; n],
            PcgStats {
                iterations: 0,
                rel_residual: 0.0,
            },
        ));
    }
    let kappa = params.kappa();
    let kappa_sq = kappa * kappa;
    let mut inv_m = Vec::with_capacity(n);
    for iy in 0..mesh.ny {
        for ix in 0..mesh.nx {
            let (cols, vals, len) = mesh.k_row_entries(ix, iy, kappa_sq);
            let idx = mesh.node_index(ix, iy);
            let mut d = 0.0_f64;
            for slot in 0..len {
                if cols[slot] == idx {
                    d = vals[slot];
                    break;
                }
            }
            if !d.is_finite() || d <= 0.0 {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("non-positive K diagonal at node {idx}"),
                ));
            }
            inv_m.push(1.0 / d);
        }
    }

    let mut x = vec![0.0_f64; n];
    let mut r = rhs.to_vec();
    let mut z = vec![0.0_f64; n];
    for i in 0..n {
        z[i] = inv_m[i] * r[i];
    }
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    if !rz.is_finite() || rz <= 0.0 {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "K-PCG initial preconditioned inner product non-positive or non-finite",
        ));
    }
    let mut kp = vec![0.0_f64; n];

    for iter in 1..=max_iters {
        apply_k_matrix_free(mesh, params, &p, &mut kp)?;
        let pkp = dot(&p, &kp);
        if !pkp.is_finite() || pkp <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("K-PCG curvature non-positive at iter {iter}"),
            ));
        }
        let alpha = rz / pkp;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * kp[i];
        }
        let rel = det::sqrt(dot(&r, &r)) / rhs_norm;
        if !rel.is_finite() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("K-PCG residual became non-finite at iter {iter}"),
            ));
        }
        if rel <= tol {
            return Ok((
                x,
                PcgStats {
                    iterations: iter,
                    rel_residual: rel,
                },
            ));
        }
        for i in 0..n {
            z[i] = inv_m[i] * r[i];
        }
        let rz_new = dot(&r, &z);
        if !rz_new.is_finite() || rz_new <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("K-PCG preconditioned inner product failed at iter {iter}"),
            ));
        }
        let beta = rz_new / rz;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
        rz = rz_new;
    }

    let final_rel = det::sqrt(dot(&r, &r)) / rhs_norm;
    Err(Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        format!(
            "solve_k_pcg failed to reach rel_tol={tol:.3e} in {max_iters} iters (final rel={final_rel:.3e})"
        ),
    ))
}

/// Draw one exact standard-normal vector using keyed `PhiloxStream` + `det::norm_ppf`.
pub(crate) fn draw_standard_normal_vec(
    seed_root: u64,
    partition: u32,
    domain: u32,
    realization: u64,
    n: usize,
) -> Vec<f64> {
    let mut rng = PhiloxStream::new(RngKey {
        seed_root,
        partition,
        domain,
        var_group: 0,
        realization: realization as u32,
        brick: realization >> 32,
    });
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        // Map u64 uniformly into open interval (0, 1) strictly away from 0 and 1.
        let u = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
        out.push(det::norm_ppf(u));
    }
    out
}

/// Draw an exact SPDE–Matérn($\nu = 1$) GMRF prior sample $w \sim \mathcal{N}(0, Q^{-1})$ by solving
/// $K w = \tau^{-1} \tilde{C}^{1/2} z$ using a direct AMD LDLᵀ factorization of $K$.
///
/// Exact covariance: $\text{Cov}(w) = \tau^{-2} K^{-1} \tilde{C} K^{-1} = Q^{-1}$.
pub fn sample_spde_prior_direct(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    seed_root: u64,
    realization: u64,
) -> Result<Vec<f64>, Refusal> {
    let k_csr = assemble_k_csr(mesh, params)?;
    let sym = SymbolicLdlt::analyze(&k_csr, DirectOrdering::Amd).map_err(|e| {
        Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("SPDE K symbolic LDLT failed: {e}"),
        )
    })?;
    let fac = sym.factor(&k_csr, &LdltOptions::default()).map_err(|e| {
        Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("SPDE K numeric LDLT failed: {e}"),
        )
    })?;
    sample_spde_prior_with_factor(mesh, params, &fac, seed_root, realization)
}

/// Draw an exact SPDE–Matérn($\nu = 1$) prior sample reusing a pre-factored `LdltFactor` of $K$.
pub fn sample_spde_prior_with_factor(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    k_factor: &LdltFactor,
    seed_root: u64,
    realization: u64,
) -> Result<Vec<f64>, Refusal> {
    mesh.validate()?;
    params.validate()?;
    let n = mesh.n_nodes();
    let z = draw_standard_normal_vec(seed_root, SPDE_PRIOR_PARTITION, 0, realization, n);
    let inv_tau = 1.0 / params.tau();
    let areas = mesh.lump_mass_diag();
    let mut rhs = Vec::with_capacity(n);
    for i in 0..n {
        rhs.push(inv_tau * det::sqrt(areas[i]) * z[i]);
    }
    k_factor.solve(&rhs).map_err(|e| {
        Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("SPDE K LDLT solve failed: {e}"),
        )
    })
}

/// Draw an exact SPDE–Matérn($\nu = 1$) prior sample $w \sim \mathcal{N}(0, Q^{-1})$ matrix-free via PCG.
pub fn sample_spde_prior_pcg(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    seed_root: u64,
    realization: u64,
    rel_tol: Real,
    max_iters: usize,
) -> Result<Vec<f64>, Refusal> {
    mesh.validate()?;
    params.validate()?;
    let n = mesh.n_nodes();
    let z = draw_standard_normal_vec(seed_root, SPDE_PRIOR_PARTITION, 0, realization, n);
    let inv_tau = 1.0 / params.tau();
    let areas = mesh.lump_mass_diag();
    let mut rhs = Vec::with_capacity(n);
    for i in 0..n {
        rhs.push(inv_tau * det::sqrt(areas[i]) * z[i]);
    }
    let (w, _) = solve_k_pcg(mesh, params, &rhs, rel_tol, max_iters)?;
    Ok(w)
}

/// Build the exact Papandreou–Yuille (2010) Perturb-and-Map right-hand side
/// $b = \tau K (\tilde{C}^{-1/2} z_1) + D^{1/2} z_2$ whose covariance is identically
/// $\text{Cov}(b) = Q + D = H$.
pub(crate) fn perturb_and_map_rhs(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    diag_add: &[f64],
    seed_root: u64,
    realization: u64,
) -> Result<Vec<f64>, Refusal> {
    mesh.validate()?;
    params.validate()?;
    let n = mesh.n_nodes();
    if diag_add.len() != n {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "perturb_and_map_rhs diag_add length mismatch",
        ));
    }
    let z1 = draw_standard_normal_vec(seed_root, SPDE_POSTERIOR_PARTITION, 1, realization, n);
    let z2 = draw_standard_normal_vec(seed_root, SPDE_POSTERIOR_PARTITION, 2, realization, n);
    let areas = mesh.lump_mass_diag();
    let tau = params.tau();
    let mut scaled_z1 = Vec::with_capacity(n);
    for i in 0..n {
        scaled_z1.push(tau * z1[i] / det::sqrt(areas[i]));
    }
    let mut rhs = vec![0.0_f64; n];
    apply_k_matrix_free(mesh, params, &scaled_z1, &mut rhs)?;
    for i in 0..n {
        if diag_add[i] > 0.0 {
            rhs[i] += det::sqrt(diag_add[i]) * z2[i];
        }
    }
    Ok(rhs)
}

/// Draw an exact Gaussian Laplace posterior realization $w \sim \mathcal{N}(w^*, H^{-1})$ via
/// Papandreou–Yuille Perturb-and-Map reusing the direct LDLᵀ factor of $H = Q + \text{diag}(d)$.
pub fn sample_laplace_posterior_with_factor(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    mode: &[f64],
    diag_add: &[f64],
    h_factor: &LdltFactor,
    seed_root: u64,
    realization: u64,
) -> Result<Vec<f64>, Refusal> {
    let n = mesh.n_nodes();
    if mode.len() != n || diag_add.len() != n {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "sample_laplace_posterior_with_factor length mismatch",
        ));
    }
    let rhs = perturb_and_map_rhs(mesh, params, diag_add, seed_root, realization)?;
    let eps = h_factor.solve(&rhs).map_err(|e| {
        Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("Laplace posterior Perturb-and-Map LDLT solve failed: {e}"),
        )
    })?;
    let mut draw = Vec::with_capacity(n);
    for i in 0..n {
        draw.push(mode[i] + eps[i]);
    }
    Ok(draw)
}

/// Draw a Gaussian Laplace posterior realization $w \sim \mathcal{N}(w^*, H^{-1})$ matrix-free via
/// Papandreou–Yuille Perturb-and-Map + Jacobi-PCG (supports meshes up to $10^6$ nodes).
#[allow(clippy::too_many_arguments)]
pub fn sample_laplace_posterior_pcg(
    mesh: &RegularMesh2D,
    params: &SpdeParams,
    mode: &[f64],
    diag_add: &[f64],
    q_diag: &[f64],
    seed_root: u64,
    realization: u64,
    rel_tol: Real,
    max_iters: usize,
) -> Result<Vec<f64>, Refusal> {
    let n = mesh.n_nodes();
    if mode.len() != n || diag_add.len() != n || q_diag.len() != n {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "sample_laplace_posterior_pcg length mismatch",
        ));
    }
    let rhs = perturb_and_map_rhs(mesh, params, diag_add, seed_root, realization)?;
    let (eps, _) = solve_hessian_pcg(mesh, params, diag_add, q_diag, &rhs, rel_tol, max_iters)?;
    let mut draw = Vec::with_capacity(n);
    for i in 0..n {
        draw.push(mode[i] + eps[i]);
    }
    Ok(draw)
}

#[inline]
pub(crate) fn canon_f64_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

#[inline]
pub(crate) fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut acc = 0.0_f64;
    for i in 0..a.len() {
        acc += a[i] * b[i];
    }
    acc
}
