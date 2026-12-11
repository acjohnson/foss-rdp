/* Verify the actual exported pointer is a usable NSString, not a dummy address. */
extern void *dlopen(const char *, int);
extern void *dlsym(void *, const char *);
extern char *dlerror(void);
extern int puts(const char *);
extern int strcmp(const char *, const char *);
int main(int argc, char **argv) {
    if (argc != 2) return 2;
    void *metal = dlopen(argv[1], 2);
    if (!metal) { puts(dlerror()); return 10; }
    void **key = (void **)dlsym(metal, "MTLCommandBufferEncoderInfoErrorKey");
    if (!key || !*key) return 11;
    void *objc = dlopen("/usr/lib/libobjc.A.dylib", 2);
    if (!objc) { puts(dlerror()); return 12; }
    void *(*selector)(const char *) = (void *(*)(const char *))dlsym(objc, "sel_registerName");
    const char *(*send)(void *, void *) = (const char *(*)(void *, void *))dlsym(objc, "objc_msgSend");
    if (!selector || !send) return 13;
    const char *text = send(*key, selector("UTF8String"));
    if (!text || strcmp(text, "MTLCommandBufferEncoderInfoErrorKey")) return 14;
    /* Re-exporting the original backend must retain this genuine device API. */
    if (!dlsym(metal, "MTLCreateSystemDefaultDevice")) return 15;
    puts("METAL_DIAGNOSTIC_KEY_NSSTRING_OK_BACKEND_REEXPORTED");
    return 0;
}
