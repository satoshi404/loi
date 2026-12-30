use super::*;
pub(crate) const ALL_HELPER_SYMBOLS: &[&str] = &[
    "loi_stdio_read_exact",
    "loi_stdio_write_all",
    "loi_stdio_flush",
    "loi_os_has_env",
    "loi_os_env_i32",
    "loi_os_getenv",
    "loi_os_errno",
    "loi_io_open",
    "loi_os_path_exists",
    "loi_io_read",
    "loi_io_write",
    "loi_net_tcp_connect",
    "loi_net_send",
    "loi_net_recv",
];
pub(crate) fn loi_net_helpers_tcp(sz: &str, lg: &str) -> String {
    String::from(r#"
declare i32 @socket(i32, i32, i32)
declare i32 @connect(ptr, ptr, i32)
declare i32 @htons(i32)
declare i32 @inet_addr(ptr)
declare __SZ__ @send(i32, ptr, __SZ__, i32)
declare __SZ__ @recv(i32, ptr, __SZ__, i32)
define i32 @loi_net_tcp_connect(ptr %host, i32 %port) {
entry:
  %missing = icmp eq ptr %host, null
  %zero_port = icmp eq i32 %port, 0
  %too_large = icmp ugt i32 %port, 65535
  %invalid_port = or i1 %zero_port, %too_large
  %invalid = or i1 %missing, %invalid_port
  br i1 %invalid, label %fail, label %socket
socket:
  %fd = call i32 @socket(i32 2, i32 1, i32 0)
  %failed = icmp slt i32 %fd, 0
  br i1 %failed, label %fail, label %address
address:
  %sockaddr = alloca [16 x i8]
  %base = getelementptr [16 x i8], ptr %sockaddr, __SZ__ 0, __SZ__ 0
  store i8 2, ptr %base
  %zero = getelementptr [16 x i8], ptr %sockaddr, __SZ__ 0, __SZ__ 1
  store i8 0, ptr %zero
  %port_word = call i32 @htons(i32 %port)
  %port_net = trunc i32 %port_word to i16
  %port_ptr = getelementptr [16 x i8], ptr %sockaddr, __SZ__ 0, i64 2
  store i16 %port_net, ptr %port_ptr
  %addr = call i32 @inet_addr(ptr %host)
  %bad_addr = icmp eq i32 %addr, -1
  br i1 %bad_addr, label %close, label %addr_store
addr_store:
  %addr_ptr = getelementptr [16 x i8], ptr %sockaddr, __SZ__ 0, i64 4
  store i32 %addr, ptr %addr_ptr
  %status = call i32 @connect(i32 %fd, ptr %base, i32 16)
  %connected = icmp eq i32 %status, 0
  br i1 %connected, label %ok, label %close
close:
  %closed = call i32 @close(i32 %fd)
  br label %fail
fail:
  ret i32 -1
ok:
  ret i32 %fd
}"#)
}
pub(crate) fn loi_net_helpers_sendrecv(sz: &str, lg: &str) -> String {
    String::from(r#"
define i64 @loi_net_send(i32 %fd, %LoiSlice %data) {
entry:
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %fail, label %check_data
check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %bad_buffer = and i1 %has_data, %missing
  br i1 %bad_buffer, label %fail, label %send
send:
  %written = call __SZ__ @send(i32 %fd, ptr %buffer, __SZ__ %len, i32 0)
__NET_SEND_RETURN__
fail:
  ret i64 -1
}
define i64 @loi_net_recv(i32 %fd, ptr %data_ptr) {
entry:
  %data = load %LoiSlice, ptr %data_ptr
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %fail, label %check_data
check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %bad_buffer = and i1 %has_data, %missing
  br i1 %bad_buffer, label %fail, label %recv
recv:
  %received = call __SZ__ @recv(i32 %fd, ptr %buffer, __SZ__ %len, i32 0)
__NET_RECV_RETURN__
fail:
  ret i64 -1
}
"#)
}
pub(crate) fn loi_net_helpers(sz: &str, lg: &str) -> String {
    let mut s = loi_net_helpers_tcp(sz, lg);
    s.push_str(&loi_net_helpers_sendrecv(sz, lg));
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "__NET_SEND_RETURN__",
            "  %written64 = sext i32 %written to i64\n  ret i64 %written64",
        );
        s = s.replace(
            "__NET_RECV_RETURN__",
            "  %received64 = sext i32 %received to i64\n  ret i64 %received64",
        );
    } else {
        s = s.replace("__NET_SEND_RETURN__", "  ret i64 %written");
        s = s.replace("__NET_RECV_RETURN__", "  ret i64 %received");
    }
    s
}
