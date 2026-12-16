// `BcRef::operator_arrow` (unsound `*const T as *mut T` cast) was removed;
// mutations go through `BcFunction` / `BcInstHelper` safely by `BcOp` index.
