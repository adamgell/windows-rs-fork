//! library user32.dll
// Calling conventions as written in the source. clang folds these away in the
// canonical type on a 64-bit target but preserves the as-written attribute in
// the type spelling, so the source intent is recovered faithfully.

#define WINAPI __stdcall

extern "C" {
    // __stdcall / WINAPI -> extern "system" (the Win32 default convention).
    int WINAPI StdcallFunc(int a);

    // __cdecl -> extern "C".
    int __cdecl CdeclFunc(int a);

    // __fastcall -> extern "fastcall".
    int __fastcall FastcallFunc(int a);

    // No explicit convention in an extern "C" block defaults to __cdecl, so it
    // remains faithful to emit extern "C".
    int PlainFunc(int a);

    // A callback parameter carries its own (__cdecl) convention; the function's
    // own (__stdcall) convention must still be recovered correctly.
    void WINAPI WithCallback(int (__cdecl *callback)(int));
}
