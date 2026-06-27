// Partition A (namespace `Win.A`) owns the shared handle `HFOO` by *claim* — no
// function here references it, so only the claim pulls it in. It also references
// the shared alias `PSHARED`, which partition B references too.
#include "shared.inl"

void AThing(PSHARED p);
