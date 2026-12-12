#include <stdint.h>
#include <limits.h>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

/* xdpw may omit SPA_DATA_FLAG_READABLE on its SHM buffers. Current PipeWire
 * maps those with PROT_NONE. Repair only a validated readable file-backed
 * capture mapping in this disposable compatibility runtime; never synthesize
 * pixels or change portal consent. */
int foss_capture_readable_memfd(void *data, uint32_t size, int64_t fd, uint32_t offset) {
    if (fd < 0 || fd > INT_MAX) return -1;
    struct stat st;
    int mode = fcntl((int)fd, F_GETFL);
    long page = sysconf(_SC_PAGESIZE);
    if (!data || !size || page <= 0 || mode < 0 ||
        (mode & O_ACCMODE) == O_WRONLY || fstat((int)fd, &st) ||
        !S_ISREG(st.st_mode) || st.st_size < 0 ||
        (uint64_t)offset + size > (uint64_t)st.st_size) return -1;
    uintptr_t base = (uintptr_t)data & ~((uintptr_t)page - 1);
    size_t length = (uintptr_t)data - base + size;
    return mprotect((void *)base, length, PROT_READ);
}
