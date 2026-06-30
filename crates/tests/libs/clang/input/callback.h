// Function pointer typedef (callback).
typedef int (*CompareFunc)(const void* a, const void* b);
typedef void (*NotifyCallback)(int code, const char* message);

// Variadic function-pointer typedef: cannot be represented as a metadata
// delegate, so it is emitted as an opaque pointer alias (*mut u8) rather than a
// callback, keeping references to it resolvable.
typedef unsigned long (*DbgPrint)(const char* format, ...);
