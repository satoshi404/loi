use super::*;

pub(crate) const LLVM_NET_HELPERS: &[&str] = &["loi_net_tcp_connect", "loi_net_send", "loi_net_recv"];

pub(crate) fn loi_read_line_helper(sz: &str, lg: &str) -> String {
    let mut s = String::from(include_str!("runtime/read_line_helper.ll"));
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "icmp ugt i32 %cur_cap, 9223372036854775807",
            "icmp ugt i32 %cur_cap, 2147483647",
        );
    }
    s
}

