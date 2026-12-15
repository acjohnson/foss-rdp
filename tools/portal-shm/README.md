# Experimental xdg-desktop-portal-wlr SHM allocator patch

This is a producer-side experiment against upstream xdg-desktop-portal-wlr
v0.8.5, not a change to foss-rdp or a replacement for a distribution package.
Its screencast SHM branch creates and sizes a fresh FD for each new buffer
before importing it. The patch tries a shrink-sealed Linux MemFd for that
allocation, keeping the existing sized `shm_open` fallback. It does not seal
against writes, so the compositor can still fill and reuse the buffer.

In a separate checkout of upstream v0.8.5, review and apply with
`git apply --unidiff-zero /path/to/xdpw-0.8.5-shrink-seal.patch`, then follow
upstream build instructions. Test the portal in an isolated Wayland session
before using it in a normal session; do not overwrite the system binary.
A successful build alone does not verify portal activation or buffer use.

With the test portal active, check that the server logs `path=mapped` and that
`PIPEWIRE_CALLBACK_JSON` reports nonzero `memfd_mapped_frames`. Then compare
against forced `pread` at fixed capture/coded geometry and workload. Until
that comparison, no throughput improvement is established on Budgie/labwc.
