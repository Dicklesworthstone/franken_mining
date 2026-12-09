//! Adit 3D voxel-mesh extraction, glTF 2.0 / GLB export, and static viewer HTML digest slice
//! (`fmine-view` + `fmine-geom`, `BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! Read-only boundary: exports GLB 2.0 and static viewer HTML strictly in memory, returning header
//! metrics, bounding box, vertex/triangle counts, and canonical SHA-256 digests with zero disk writes.

use std::path::Path;

use fmine_core::hash::sha256;
use fmine_crs::CrsId;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_geom::vdb::VdbGrid;
use fmine_registry::toml_subset::TomlDoc;
use fmine_view::gltf::{GltfSceneInput, export_gltf_scene, inspect_glb_header};
use fmine_view::viewer::render_static_viewer_html;
use fmine_view::voxel_mesh::{VoxelGridFrame, extract_voxel_surface_mesh};

use crate::geotech::{
    SliceInput, default_next_actions, fmt_f64, invalid_input, load_worksheet, parse_f64_csv,
    parse_slice_args, row_opt_i64, row_req_u64, top_opt_str, top_req_str,
};
use crate::{Envelope, json_string as js};

pub(super) const VERB: &str = "view export";
pub(super) const USAGE: &str = "view export (--synthetic | --input <worksheet.toml>)";
pub(super) const SCHEMA: &str = "fmine.view-export.v1";

const NO_CLAIM: &str = "Extracts an in-memory voxel surface mesh and GLB 2.0 / static HTML viewer digests from declared synthetic or worksheet geometry only. Performs no file writes and supplies no mineral reserve or engineering signoff (INV-002).";

pub(super) fn parse(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "view", "export", USAGE)
}

struct ViewInputs {
    scene_name: String,
    mesh_name: String,
    crs_label: String,
    crs_id: CrsId,
    origin_m: [f64; 3],
    voxel_size_m: [f64; 3],
    color_rgba: [f32; 4],
    voxels: Vec<([i32; 3], u8)>,
}

fn synthetic_inputs() -> ViewInputs {
    let mut voxels = Vec::new();
    for x in 0..3i32 {
        for y in 0..2i32 {
            voxels.push(([x, y, 0], 1u8));
        }
    }
    voxels.push(([1, 0, 1], 2u8));
    voxels.push(([1, 1, 1], 2u8));
    ViewInputs {
        scene_name: "SYN-STOPES-SCENE".to_string(),
        mesh_name: "syn_ore_shell".to_string(),
        crs_label: "NGM_UTM11N".to_string(),
        crs_id: CrsId::NGM_UTM11N,
        origin_m: [560_000.0, 4_530_000.0, 1_450.0],
        voxel_size_m: [10.0, 10.0, 5.0],
        color_rgba: [0.85, 0.65, 0.15, 1.0],
        voxels,
    }
}

fn parse_vec3(raw: &str, key: &str) -> Result<[f64; 3], Refusal> {
    let v = parse_f64_csv(raw, key)?;
    if v.len() != 3 {
        return Err(invalid_input(format!("'{key}' must have exactly 3 values")));
    }
    Ok([v[0], v[1], v[2]])
}

fn parse_crs(raw: &str) -> Result<CrsId, Refusal> {
    match raw {
        "EPSG:4326" => Ok(CrsId::Epsg4326),
        "NGM_UTM11N" | "EPSG:32611" => Ok(CrsId::NGM_UTM11N),
        "REKO_DIQ_UTM41N" | "EPSG:32641" => Ok(CrsId::REKO_DIQ_UTM41N),
        other => Err(invalid_input(format!(
            "unsupported crs '{other}' (expected EPSG:4326|NGM_UTM11N|REKO_DIQ_UTM41N)"
        ))),
    }
}

fn parse_worksheet(doc: &TomlDoc) -> Result<ViewInputs, Refusal> {
    let crs_label = top_opt_str(doc, "crs")?.unwrap_or("NGM_UTM11N").to_string();
    let crs_id = parse_crs(&crs_label)?;
    let origin_m = parse_vec3(top_req_str(doc, "origin_m_csv")?, "origin_m_csv")?;
    let voxel_size_m = parse_vec3(top_req_str(doc, "voxel_size_m_csv")?, "voxel_size_m_csv")?;
    let mut voxels = Vec::new();
    for row in doc.rows_of("voxel") {
        let req_i32 = |k: &str| -> Result<i32, Refusal> {
            let v = row_opt_i64(row, k)?.ok_or_else(|| {
                invalid_input(format!("line {}: [[voxel]] missing '{k}'", row.line))
            })?;
            i32::try_from(v).map_err(|_| invalid_input(format!("[[voxel]].{k} overflows i32")))
        };
        let ix = req_i32("x")?;
        let iy = req_i32("y")?;
        let iz = req_i32("z")?;
        let code = u8::try_from(row_req_u64(row, "code")?)
            .map_err(|_| invalid_input("[[voxel]].code must be 0..=255"))?;
        voxels.push(([ix, iy, iz], code));
        if voxels.len() > 4096 {
            return Err(invalid_input(
                "at most 4096 voxels supported in interactive CLI slice",
            ));
        }
    }
    if voxels.is_empty() {
        return Err(invalid_input(
            "worksheet requires at least one [[voxel]] row",
        ));
    }
    Ok(ViewInputs {
        scene_name: top_req_str(doc, "scene_name")?.to_string(),
        mesh_name: top_req_str(doc, "mesh_name")?.to_string(),
        crs_label,
        crs_id,
        origin_m,
        voxel_size_m,
        color_rgba: [0.25, 0.62, 0.86, 1.0],
        voxels,
    })
}

pub(super) fn execute(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, vi) = match input {
        SliceInput::Synthetic => ("synthetic", "null".to_string(), synthetic_inputs()),
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "view export worksheet", SCHEMA)
                .and_then(|(doc, src)| parse_worksheet(&doc).map(|v| (src, v)))
            {
                Ok((src, v)) => ("worksheet", src, v),
                Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
            }
        }
    };

    let mut grid = VdbGrid::new(0u8);
    for &(coord, val) in &vi.voxels {
        grid.set(coord, val);
    }
    let active_voxels = grid.active_count();
    let frame = VoxelGridFrame {
        origin_m: vi.origin_m,
        voxel_size_m: vi.voxel_size_m,
        crs_id: vi.crs_id,
    };
    let map_err = |e: fmine_view::ViewError| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("fmine-view: {e}"),
        )
    };
    let mesh = match extract_voxel_surface_mesh(&vi.mesh_name, &grid, &frame, vi.color_rgba, None) {
        Ok(m) => m,
        Err(e) => return Envelope::refused(VERB, map_err(e), default_next_actions()),
    };
    let min_pos = mesh.min_pos;
    let max_pos = mesh.max_pos;
    let export = match export_gltf_scene(&GltfSceneInput {
        scene_name: vi.scene_name.clone(),
        meshes: vec![mesh],
    }) {
        Ok(x) => x,
        Err(e) => return Envelope::refused(VERB, map_err(e), default_next_actions()),
    };
    let header = match inspect_glb_header(&export.glb_bytes) {
        Ok(h) => h,
        Err(e) => return Envelope::refused(VERB, map_err(e), default_next_actions()),
    };
    let html = render_static_viewer_html(&export);
    let html_sha = sha256(html.as_bytes()).to_string();
    let scene_sha = export.scene_sha256.to_string();

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"scene_name\":{},\"mesh_name\":{},\"crs\":{},\"active_voxels\":{},\"vertex_count\":{},\"triangle_count\":{},\"bbox_min_m\":[{},{},{}],\"bbox_max_m\":[{},{},{}],\"glb\":{{\"version\":{},\"total_length\":{},\"json_chunk_len\":{},\"bin_chunk_len\":{},\"sha256\":{}}},\"gltf_json_bytes\":{},\"viewer_html\":{{\"bytes\":{},\"sha256\":{}}}}}",
        js(SCHEMA),
        js(mode),
        js(&export.scene_name),
        js(&vi.mesh_name),
        js(&vi.crs_label),
        active_voxels,
        export.vertex_count,
        export.triangle_count,
        fmt_f64(f64::from(min_pos[0])),
        fmt_f64(f64::from(min_pos[1])),
        fmt_f64(f64::from(min_pos[2])),
        fmt_f64(f64::from(max_pos[0])),
        fmt_f64(f64::from(max_pos[1])),
        fmt_f64(f64::from(max_pos[2])),
        header.version,
        header.total_length,
        header.json_chunk_len,
        header.bin_chunk_len,
        js(&scene_sha),
        export.gltf_json.len(),
        html.len(),
        js(&html_sha),
    );
    let md = format!(
        "# 3D Voxel Scene Export Digest (`{}`)\n\n- Mode: `{mode}` | CRS: `{}`\n- Active voxels: `{active_voxels}` | Vertices: `{}` | Triangles: `{}`\n- GLB v{}: `{} B` (`sha256:{scene_sha}`)\n- Static viewer HTML: `{} B` (`sha256:{html_sha}`)\n\n{NO_CLAIM}\n",
        export.scene_name,
        vi.crs_label,
        export.vertex_count,
        export.triangle_count,
        header.version,
        header.total_length,
        html.len(),
    );
    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(scene_sha);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}
