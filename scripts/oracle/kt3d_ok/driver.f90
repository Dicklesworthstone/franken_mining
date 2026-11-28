! Driver for the kt3d ordinary-kriging oracle (bd-238, GATE-STRATA-G1, PO-STRATA-5).
!
! assemble.py compiles this file with pygslib's kt3d.f90 and its GSLIB helpers (fetched and checked by sha256)
! under -fdefault-real-8, so every REAL in kt3d is a double. It reads cases on stdin and writes, for each target,
! kt3d's ordinary-kriging answer and the samples and weights it used, to unit 11 (kt3d_out.txt). kt3d is called
! once per target, so its per-call outputs (na and the debug arrays) belong to that target.
!
! Input, free format, per case:
!   nd; then nd lines x y z v
!   c0 nst; then nst lines it cc aa aa1 aa2 ang1 ang2 ang3
!   radius radius1 radius2 sang1 sang2 sang3 ndmin ndmax
!   xsiz ysiz zsiz nxdis nydis nzdis
!   nx ny nz xmn ymn zmn            (the super-block grid kt3d's search is built on)
!   nt; then nt lines x y z
! Output, per target: "target x y z na est var lagrange", then, when it was estimated, na lines
! "used x y z v weight" in kt3d's order, nearest first.
program kt3d_driver
    use commons, only: UNEST
    implicit none
    integer, parameter :: maxdt = 9
    integer :: ncase, icase, nd, nst, ndmin, ndmax, nxdis, nydis, nzdis, nx, ny, nz, nt, i, k
    real, allocatable :: x(:), y(:), z(:), vr(:), ve(:), bh(:)
    real, allocatable :: cc(:), aa(:), aa1(:), aa2(:), ang1(:), ang2(:), ang3(:), anis1(:), anis2(:)
    integer, allocatable :: it(:)
    real :: c0, radius, radius1, radius2, sang1, sang2, sang3, sanis1, sanis2
    real :: xsiz, ysiz, zsiz, xmn, ymn, zmn, skmean, id2power
    real :: tx(1), ty(1), tz(1), ext(1), est(1), kvar(1), lagr(1), wmean(1), id2(1), nn(1), cdf(1, 1), cut(1)
    integer :: idrif(maxdt), neq, na
    real*8 :: cbb
    real, allocatable :: dx(:), dy(:), dz(:), dv(:), dwt(:), dkv(:), dkm(:, :)
    real :: dxt, dyt, dzt
    character(len=250) :: errors, warns

    ! kt3d reports an unestimated or singular target as UNEST, which is 0 unless set.
    UNEST = -999.0
    open(unit=11, file='kt3d_out.txt', status='replace', action='write')
    read(*, *) ncase
    do icase = 1, ncase
        read(*, *) nd
        allocate(x(nd), y(nd), z(nd), vr(nd), ve(nd), bh(nd))
        do i = 1, nd
            read(*, *) x(i), y(i), z(i), vr(i)
        end do
        ve = 0.0
        bh = 1.0
        read(*, *) c0, nst
        allocate(it(nst), cc(nst), aa(nst), aa1(nst), aa2(nst), ang1(nst), ang2(nst), ang3(nst), anis1(nst), &
            anis2(nst))
        do k = 1, nst
            read(*, *) it(k), cc(k), aa(k), aa1(k), aa2(k), ang1(k), ang2(k), ang3(k)
            anis1(k) = aa1(k) / aa(k)
            anis2(k) = aa2(k) / aa(k)
        end do
        read(*, *) radius, radius1, radius2, sang1, sang2, sang3, ndmin, ndmax
        sanis1 = radius1 / radius
        sanis2 = radius2 / radius
        read(*, *) xsiz, ysiz, zsiz, nxdis, nydis, nzdis
        read(*, *) nx, ny, nz, xmn, ymn, zmn
        allocate(dx(ndmax), dy(ndmax), dz(ndmax), dv(ndmax), dwt(ndmax + maxdt + 2), dkv(ndmax + maxdt + 2), &
            dkm(ndmax + maxdt + 2, ndmax + maxdt + 2))
        read(*, *) nt
        write(11, '(a,i0)') 'case ', icase
        do k = 1, nt
            read(*, *) tx(1), ty(1), tz(1)
            idrif = 0
            skmean = 0.0
            id2power = 2.0
            ext = 0.0
            cut = 0.0
            errors = ''
            warns = ''
            dx = 0.0
            dy = 0.0
            dz = 0.0
            dwt = 0.0
            ! ktype 1 (ordinary), no octants (noct 0), no per-hole limit (nbhid 0), no trend, no cross-validation
            ! (koption 0), no indicator (iktype 0), debug level 1 so the debug arrays are filled.
            call kt3d(nd, x, y, z, vr, ve, bh, &
                nx, ny, nz, xmn, ymn, zmn, xsiz, ysiz, zsiz, nxdis, nydis, nzdis, &
                radius, ndmax, ndmin, 0, 0, sang1, sang2, sang3, sanis1, sanis2, &
                idrif, &
                0, 1, skmean, 0, 0, 1, cut, &
                nst, it, c0, cc, aa, ang1, ang2, ang3, anis1, anis2, &
                1, &
                1, tx, ty, tz, ext, est, kvar, &
                cdf, &
                cbb, neq, na, dx, dy, dz, &
                dv, dwt, dxt, dyt, dzt, dkv, dkm, &
                errors, warns, &
                id2power, id2, &
                nn, &
                lagr, wmean)
            if (len_trim(errors) > 0) then
                write(11, '(a,a)') 'error ', trim(errors)
                stop 2
            end if
            write(11, '(a,3es26.17e3,i6,3es26.17e3)') 'target ', tx(1), ty(1), tz(1), na, est(1), kvar(1), lagr(1)
            if (est(1) /= UNEST) then
                do i = 1, na
                    write(11, '(a,5es26.17e3)') 'used ', dx(i), dy(i), dz(i), dv(i), dwt(i)
                end do
            end if
        end do
        deallocate(x, y, z, vr, ve, bh, it, cc, aa, aa1, aa2, ang1, ang2, ang3, anis1, anis2, dx, dy, dz, dv, dwt, &
            dkv, dkm)
    end do
    close(11)
end program kt3d_driver
