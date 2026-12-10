/* A loader boundary test, NOT a Flutter launch/rendering test. */
extern int puts(const char *);
extern void *dlopen(const char *, int);
extern void *dlsym(void *, const char *);
extern char *dlerror(void);
int main(int argc, char **argv) {
    if (argc != 2) return 2;
    void *library = dlopen(argv[1], 2);
    if (!library) { puts(dlerror()); return 30; }
    if (!dlsym(library, "OBJC_CLASS_$_FlutterEngine")) {
        puts("FlutterEngine Objective-C class symbol not found");
        return 31;
    }
    puts("FLUTTER_MACOS_ENGINE_LOAD_OK_NOT_RENDERED");
    return 0;
}
