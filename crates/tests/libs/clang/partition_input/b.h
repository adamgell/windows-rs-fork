// Partition B (namespace `Win.B`) references A's claimed handle `HFOO` and the
// shared alias `PSHARED`. `HFOO` must resolve cross-namespace to `Win.A` (the
// in-house owner), while `PSHARED` — which both partitions emit — must stay a
// local typedef and never be wrongly qualified to A.
#include "shared.inl"

void BThing(HFOO h, PSHARED p);

LRESULT BReturn(void);
