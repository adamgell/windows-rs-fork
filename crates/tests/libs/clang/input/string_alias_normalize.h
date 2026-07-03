// String-pointer aliases (`LPCWSTR`, `LPWSTR`, `LPOLESTR`, the `P*`/`PC*` spellings)
// normalise to their canonical `PWSTR`/`PCWSTR`/`PSTR`/`PCSTR` at *every* reference —
// struct field, return type, and parameter alike — so bindgen's core string projection
// applies uniformly. Const-ness follows the alias spelling (`LPCWSTR` -> `PCWSTR`,
// `LPWSTR` -> `PWSTR`); parameters additionally get SAL-driven const flips. The redundant
// `LP*`/`*OLESTR` typedef *definitions* are suppressed; the canonical four are kept.
typedef char *LPSTR;
typedef const char *LPCSTR;
typedef unsigned short *LPWSTR;
typedef const unsigned short *LPCWSTR;
typedef unsigned short *LPOLESTR;
typedef const unsigned short *LPCOLESTR;

struct STRINGS {
    LPCWSTR name;
    LPWSTR buffer;
    LPCSTR ansi;
    LPOLESTR ole;
};

LPWSTR ReturnsWide(LPCWSTR in_ptr, LPWSTR out_ptr);
