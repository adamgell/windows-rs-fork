//! library test.dll
// Forced over-alignment from `__declspec(align(N))` / `alignas(N)` raises a
// type's alignment *above* its natural field alignment. The winmd `ClassLayout`
// can only lower alignment (packing), so this is surfaced as `#[align(N)]` and
// carried through to `#[repr(C, align(N))]` by bindgen. This is the `CONTEXT` /
// #3761 fidelity class that win32metadata cannot represent.

// Leaf type whose declared alignment (16) exceeds the natural alignment of its
// two 8-byte fields. Mirrors `M128A` from `winnt.h`.
struct __declspec(align(16)) M128A {
    unsigned long long Low;
    long long High;
};

// Inherits 16-byte alignment through its `M128A` field, so it needs no attribute
// of its own — the alignment is derived from the field and propagated by bindgen.
struct XmmFrame {
    M128A Xmm0;
    unsigned long Flags;
};

// The C++ `alignas` keyword form, raising alignment to 32.
struct alignas(32) OverAligned {
    int value;
};
