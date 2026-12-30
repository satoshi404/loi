use super::*;
pub(crate) fn loi_slice_runtime(sz: &str, lg: &str) -> String {
    let mut s = String::from(include_str!("runtime/slice_runtime.ll"));
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace("mul i32 %next.capacity, 24", "mul i32 %next.capacity, 12");
    }
    s
}
