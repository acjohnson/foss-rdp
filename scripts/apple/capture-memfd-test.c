/* Bounds/protection regression test, not desktop-capture evidence. */
#include <assert.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>
extern int foss_capture_readable_memfd(void *, uint32_t, int64_t, uint32_t);
int main(void) {
    char name[] = "/tmp/foss-capture-memfd-XXXXXX";
    int fd = mkstemp(name);
    assert(fd >= 0);
    unlink(name);
    assert(ftruncate(fd, 4096) == 0);
    assert(pwrite(fd, "Z", 1, 0) == 1);
    void *mapping = mmap(NULL, 4096, PROT_NONE, MAP_SHARED, fd, 0);
    assert(mapping != MAP_FAILED);
    assert(foss_capture_readable_memfd(NULL, 4096, fd, 0) != 0);
    assert(foss_capture_readable_memfd(mapping, 0, fd, 0) != 0);
    assert(foss_capture_readable_memfd(mapping, 4096, -1, 0) != 0);
    assert(foss_capture_readable_memfd(mapping, 4096, INT64_MAX, 0) != 0);
    assert(foss_capture_readable_memfd(mapping, 4097, fd, 0) != 0);
    assert(foss_capture_readable_memfd(mapping, 4096, fd, 1) != 0);
    assert(foss_capture_readable_memfd(mapping, 4096, fd, 0) == 0);
    assert(((const char *)mapping)[0] == 'Z');
    munmap(mapping, 4096);
    close(fd);
    return 0;
}
