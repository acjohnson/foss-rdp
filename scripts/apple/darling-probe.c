/* SDK-free Mach-O runtime probe. These are C ABI declarations, not Apple SDK
 * headers. This tests Darwin libc/loader behavior, NOT Flutter or Metal. */
extern int puts(const char *);
extern void *malloc(unsigned long);
extern void free(void *);
extern void *dlopen(const char *, int);
extern void *dlsym(void *, const char *);
extern int dlclose(void *);
extern char *dlerror(void);

int main(int argc, char **argv) {
    void *memory = malloc(4096);
    if (!memory) return 10;
    ((volatile char *)memory)[4095] = 42;
    if (((volatile char *)memory)[4095] != 42) return 11;
    free(memory);
    puts("DARLING_LIBC_OK");
    if (argc == 1) return 0;
    if (argc != 2) return 12;

    /* Optional actual foss-rdp dylib, never a replacement/stub library. */
    void *library = dlopen(argv[1], 2); /* Darwin RTLD_NOW */
    if (!library) { puts(dlerror()); return 20; }
    const char *(*version)(void) = (const char *(*)(void))dlsym(library, "frdp_version");
    int (*ping)(const char *, unsigned short, char **) =
        (int (*)(const char *, unsigned short, char **))dlsym(library, "frdp_ping");
    void (*string_free)(char *) = (void (*)(char *))dlsym(library, "frdp_string_free");
    if (!version || !ping || !string_free) return 21;
    const char *value = version();
    if (!value || !value[0]) return 22;
    puts(value);
    char *error = (char *)0;
    if (ping((const char *)0, 0, &error) != -1 || !error || !error[0]) return 23;
    string_free(error);
    string_free((char *)0);
    puts("FOSS_RDP_DYLIB_ABI_OK");
    /* Rust runtimes can own process-lifetime state; don't unload the dylib. */
    return 0;
}
