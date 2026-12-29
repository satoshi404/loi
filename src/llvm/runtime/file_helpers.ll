
declare i32 @open(ptr, i32, ...)
declare i32 @access(ptr, i32)
declare __SZ__ @read(i32, ptr, __SZ__)
declare __SZ__ @write(i32, ptr, __SZ__)
define i32 @loi_io_open(ptr %path, i32 %write) {
entry:
  %missing = icmp eq ptr %path, null
  br i1 %missing, label %invalid, label %flags
flags:
  %writing = icmp ne i32 %write, 0
  %read_flags = select i1 %writing, i32 577, i32 0
  %fd = call i32 (ptr, i32, ...) @open(ptr %path, i32 %read_flags, i32 420)
  %failed = icmp slt i32 %fd, 0
  br i1 %failed, label %invalid, label %ok
invalid:
  ret i32 -1
ok:
  ret i32 %fd
}
define i1 @loi_os_path_exists(%LoiSlice %path) {
entry:
  %len = extractvalue %LoiSlice %path, 1
  %data = extractvalue %LoiSlice %path, 0
  %empty = icmp eq __SZ__ %len, 0
  br i1 %empty, label %absent, label %check_data
check_data:
  %missing = icmp eq ptr %data, null
  br i1 %missing, label %absent, label %copy
copy:
  %size = add __SZ__ %len, 1
  %buffer = call ptr @malloc(__SZ__ %size)
  %alloc_failed = icmp eq ptr %buffer, null
  br i1 %alloc_failed, label %absent, label %memcpy
memcpy:
  %copied = call ptr @memcpy(ptr %buffer, ptr %data, __SZ__ %len)
  %end = getelementptr i8, ptr %buffer, __SZ__ %len
  store i8 0, ptr %end
  %status = call i32 @access(ptr %buffer, i32 0)
  call void @free(ptr %buffer)
  %found = icmp eq i32 %status, 0
  br i1 %found, label %present, label %absent
present:
  ret i1 true
absent:
  ret i1 false
}
define i64 @loi_io_read(i32 %fd, ptr %data_ptr) {
entry:
  %data = load %LoiSlice, ptr %data_ptr
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %invalid, label %check_data
check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %invalid_buffer = and i1 %has_data, %missing
  br i1 %invalid_buffer, label %invalid, label %loop
invalid:
  ret i64 -1
loop:
  %total = phi __SZ__ [ 0, %check_data ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %read
read:
  %dest = getelementptr i8, ptr %buffer, __SZ__ %total
  %got_bytes = call __SZ__ @read(i32 %fd, ptr %dest, __SZ__ %remaining)
  %stalled = icmp slt __SZ__ %got_bytes, 1
  br i1 %stalled, label %check_error, label %got
check_error:
  %negative = icmp slt __SZ__ %got_bytes, 0
  br i1 %negative, label %invalid, label %done
got:
  %next = add __SZ__ %total, %got_bytes
  br label %loop
done:
  %result = phi __SZ__ [ %total, %loop ], [ %total, %check_error ]
__IO_READ_DONE_RETURN__
}
define i64 @loi_io_write(i32 %fd, %LoiSlice %data) {
entry:
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %invalid, label %check_data
check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %invalid_buffer = and i1 %has_data, %missing
  br i1 %invalid_buffer, label %invalid, label %loop
invalid:
  ret i64 -1
loop:
  %total = phi __SZ__ [ 0, %check_data ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %write
write:
  %source = getelementptr i8, ptr %buffer, __SZ__ %total
  %put_bytes = call __SZ__ @write(i32 %fd, ptr %source, __SZ__ %remaining)
  %stalled = icmp slt __SZ__ %put_bytes, 1
  br i1 %stalled, label %check_error_write, label %got
check_error_write:
  %negative = icmp slt __SZ__ %put_bytes, 0
  br i1 %negative, label %invalid, label %done
got:
  %next = add __SZ__ %total, %put_bytes
  br label %loop
done:
  %result = phi __SZ__ [ %total, %loop ], [ %total, %check_error_write ]
__IO_WRITE_DONE_RETURN__
}
