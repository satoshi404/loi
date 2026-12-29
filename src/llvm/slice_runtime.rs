use super::*;

pub(crate) fn loi_slice_runtime(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
%LoiCapEntry = type { ptr, __SZ__, __SZ__ }

declare i32 @fprintf(ptr, ptr, ...)
declare void @exit(i32)
declare ptr @malloc(__SZ__)
declare ptr @realloc(ptr, __SZ__)
declare i32 @memcmp(ptr, ptr, __SZ__)

@loi_arena_ptr = internal global ptr null
@loi_arena_end = internal global ptr null
@loi_cap_entries = internal global ptr null
@loi_cap_count = internal global __SZ__ 0
@loi_cap_capacity = internal global __SZ__ 0
@.loi_fail_fmt = internal constant [30 x i8] c"error: %s\0A  --> %s:%lld:%lld\0A\00"
@.loi_panic_fmt = internal constant [32 x i8] c"panic: %.*s\0A  --> %s:%lld:%lld\0A\00"
@.loi_arena_fail = internal constant [24 x i8] c"arena allocation failed\00"
@.loi_slice_alloc_fail = internal constant [26 x i8] c"slice allocation overflow\00"
@.loi_slice_repeat_overflow = internal constant [26 x i8] c"slice repetition overflow\00"
@.loi_slice_concat_overflow = internal constant [29 x i8] c"slice concatenation overflow\00"
@.loi_slice_to_cstr_overflow = internal constant [25 x i8] c"cstr conversion overflow\00"
@.loi_index_fail = internal constant [26 x i8] c"slice index out of bounds\00"
@.loi_view_fail = internal constant [25 x i8] c"view range out of bounds\00"
@.loi_len_fail = internal constant [30 x i8] c"slice length exceeds capacity\00"
@.loi_cap_fail = internal constant [29 x i8] c"capacity table out of memory\00"

define void @loi_runtime_fail(ptr %message, i64 %line, i64 %column) {
entry:
  %fmt = getelementptr inbounds [30 x i8], ptr @.loi_fail_fmt, __SZ__ 0, __SZ__ 0
  %file = getelementptr inbounds i8, ptr @.loi_source_file, __SZ__ 0
  %stream = call ptr @loi_stream(i32 2)
  %result = call i32 (ptr, ptr, ...) @fprintf(ptr %stream, ptr %fmt, ptr %message, ptr %file, i64 %line, i64 %column)
  call void @exit(i32 1)
  unreachable
}

define void @loi_panic(ptr %message, __SZ__ %length, i64 %line, i64 %column) {
entry:
  %fmt = getelementptr inbounds [32 x i8], ptr @.loi_panic_fmt, __SZ__ 0, __SZ__ 0
  %file = getelementptr inbounds i8, ptr @.loi_source_file, __SZ__ 0
  %stream = call ptr @loi_stream(i32 2)
  %length32 = trunc __SZ__ %length to i32
  %result = call i32 (ptr, ptr, ...) @fprintf(ptr %stream, ptr %fmt, i32 %length32, ptr %message, ptr %file, i64 %line, i64 %column)
  call void @exit(i32 1)
  unreachable
}

define void @loi_cap_set(ptr %data, __SZ__ %len, __SZ__ %cap) {
entry:
  %empty = icmp eq ptr %data, null
  br i1 %empty, label %done, label %scan

scan:
  %i = alloca __SZ__
  store __SZ__ 0, ptr %i
  br label %scan.cond

scan.cond:
  %at = load __SZ__, ptr %i
  %count = load __SZ__, ptr @loi_cap_count
  %more = icmp ult __SZ__ %at, %count
  br i1 %more, label %scan.body, label %append

scan.body:
  %base = load ptr, ptr @loi_cap_entries
  %slot = getelementptr %LoiCapEntry, ptr %base, __SZ__ %at
  %data.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 0
  %stored.data = load ptr, ptr %data.ptr
  %same.data = icmp eq ptr %stored.data, %data
  br i1 %same.data, label %check.len, label %next

check.len:
  %len.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 1
  %stored.len = load __SZ__, ptr %len.ptr
  %same.len = icmp eq __SZ__ %stored.len, %len
  br i1 %same.len, label %update, label %next

update:
  %cap.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 2
  store __SZ__ %cap, ptr %cap.ptr
  ret void

next:
  %advance = add __SZ__ %at, 1
  store __SZ__ %advance, ptr %i
  br label %scan.cond

append:
  %current.count = load __SZ__, ptr @loi_cap_count
  %current.capacity = load __SZ__, ptr @loi_cap_capacity
  %full = icmp uge __SZ__ %current.count, %current.capacity
  br i1 %full, label %grow, label %store

grow:
  %doubled = mul __SZ__ %current.capacity, 2
  %is.zero = icmp eq __SZ__ %current.capacity, 0
  %next.capacity = select i1 %is.zero, __SZ__ 16, __SZ__ %doubled
  %bytes = mul __SZ__ %next.capacity, 24
  %old = load ptr, ptr @loi_cap_entries
  %grown = call ptr @realloc(ptr %old, __SZ__ %bytes)
  %failed = icmp eq ptr %grown, null
  br i1 %failed, label %fail, label %install

fail:
  %message = getelementptr inbounds [28 x i8], ptr @.loi_cap_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, __SZ__ 0, __SZ__ 0)
  unreachable

install:
  store ptr %grown, ptr @loi_cap_entries
  store __SZ__ %next.capacity, ptr @loi_cap_capacity
  br label %store

store:
  %base2 = load ptr, ptr @loi_cap_entries
  %where = load __SZ__, ptr @loi_cap_count
  %new.slot = getelementptr %LoiCapEntry, ptr %base2, __SZ__ %where
  %slot.data = getelementptr %LoiCapEntry, ptr %new.slot, __SZ__ 0, i32 0
  %slot.len = getelementptr %LoiCapEntry, ptr %new.slot, __SZ__ 0, i32 1
  %slot.cap = getelementptr %LoiCapEntry, ptr %new.slot, __SZ__ 0, i32 2
  store ptr %data, ptr %slot.data
  store __SZ__ %len, ptr %slot.len
  store __SZ__ %cap, ptr %slot.cap
  %new.count = add __SZ__ %where, 1
  store __SZ__ %new.count, ptr @loi_cap_count
  ret void

done:
  ret void
}

define __SZ__ @loi_cap_get(ptr %data, __SZ__ %len) {
entry:
  %empty = icmp eq ptr %data, null
  br i1 %empty, label %fallback, label %scan

scan:
  %i = alloca __SZ__
  store __SZ__ 0, ptr %i
  br label %scan.cond

scan.cond:
  %at = load __SZ__, ptr %i
  %count = load __SZ__, ptr @loi_cap_count
  %more = icmp ult __SZ__ %at, %count
  br i1 %more, label %scan.body, label %fallback

scan.body:
  %base = load ptr, ptr @loi_cap_entries
  %slot = getelementptr %LoiCapEntry, ptr %base, __SZ__ %at
  %data.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 0
  %stored.data = load ptr, ptr %data.ptr
  %same.data = icmp eq ptr %stored.data, %data
  br i1 %same.data, label %check.len, label %next

check.len:
  %len.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 1
  %stored.len = load __SZ__, ptr %len.ptr
  %same.len = icmp eq __SZ__ %stored.len, %len
  br i1 %same.len, label %found, label %next

found:
  %cap.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 2
  %cap = load __SZ__, ptr %cap.ptr
  ret __SZ__ %cap

next:
  %advance = add __SZ__ %at, 1
  store __SZ__ %advance, ptr %i
  br label %scan.cond

fallback:
  ret __SZ__ %len
}

define void @loi_cap_restore(__SZ__ %count) {
entry:
  store __SZ__ %count, ptr @loi_cap_count
  ret void
}

define __SZ__ @loi_set_len(ptr %slice, __SZ__ %length, i64 %line, i64 %column) {
entry:
  %data.ptr = getelementptr %LoiSlice, ptr %slice, __SZ__ 0, i32 0
  %data = load ptr, ptr %data.ptr
  %len.ptr = getelementptr %LoiSlice, ptr %slice, __SZ__ 0, i32 1
  %len = load __SZ__, ptr %len.ptr
  %cap = call __SZ__ @loi_cap_get(ptr %data, __SZ__ %len)
  %valid = icmp ule __SZ__ %length, %cap
  br i1 %valid, label %ok, label %fail

fail:
  %message = getelementptr inbounds [30 x i8], ptr @.loi_len_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

ok:
  call void @loi_cap_set(ptr %data, __SZ__ %length, __SZ__ %cap)
  store __SZ__ %length, ptr %len.ptr
  ret __SZ__ %length
}

define ptr @loi_alloc(__SZ__ %size, i64 %line, i64 %column) {
entry:
  %empty = icmp eq __SZ__ %size, 0
  %minimum = select i1 %empty, __SZ__ 8, __SZ__ %size
  %rounded = add __SZ__ %minimum, 7
  %aligned = and __SZ__ %rounded, -8
  %current = load ptr, ptr @loi_arena_ptr
  %end = load ptr, ptr @loi_arena_end
  %current_int = ptrtoint ptr %current to __SZ__
  %end_int = ptrtoint ptr %end to __SZ__
  %remaining = sub __SZ__ %end_int, %current_int
  %fits = icmp uge __SZ__ %remaining, %aligned
  br i1 %fits, label %reuse, label %grow

reuse:
  %next = getelementptr i8, ptr %current, __SZ__ %aligned
  store ptr %next, ptr @loi_arena_ptr
  ret ptr %current

grow:
  %small = icmp ult __SZ__ %aligned, 65536
  %chunk_size = select i1 %small, __SZ__ 65536, __SZ__ %aligned
  %memory = call ptr @malloc(__SZ__ %chunk_size)
  %failed = icmp eq ptr %memory, null
  br i1 %failed, label %fail, label %install

fail:
  %message = getelementptr inbounds [24 x i8], ptr @.loi_arena_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

install:
  %finish = getelementptr i8, ptr %memory, __SZ__ %chunk_size
  %after = getelementptr i8, ptr %memory, __SZ__ %aligned
  store ptr %finish, ptr @loi_arena_end
  store ptr %after, ptr @loi_arena_ptr
  ret ptr %memory
}

define %LoiSlice @loi_alloc_slice(__SZ__ %count, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %has_element = icmp ne __SZ__ %element_size, 0
  br i1 %has_element, label %check, label %allocate

check:
  %limit = udiv __SZ__ -1, %element_size
  %overflow = icmp ugt __SZ__ %count, %limit
  br i1 %overflow, label %fail, label %allocate

fail:
  %message = getelementptr inbounds [26 x i8], ptr @.loi_slice_alloc_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

allocate:
  %bytes = mul __SZ__ %count, %element_size
  %data = call ptr @loi_alloc(__SZ__ %bytes, i64 %line, i64 %column)
  call void @loi_cap_set(ptr %data, __SZ__ %count, __SZ__ %count)
  %with_data = insertvalue %LoiSlice undef, ptr %data, 0
  %result = insertvalue %LoiSlice %with_data, __SZ__ %count, 1
  ret %LoiSlice %result
}

; Converte uma cstr (i8*) num slice de bytes [u8]. O slice aponta diretamente
; * para o armazenamento da cstr; não copia nem é dono da memória. 
define %LoiSlice @loi_cstr_to_slice(ptr %cstr) {
entry:
  %len = call __SZ__ @strlen(ptr %cstr)
  %with_data = insertvalue %LoiSlice undef, ptr %cstr, 0
  %result = insertvalue %LoiSlice %with_data, __SZ__ %len, 1
  ret %LoiSlice %result
}

; Converte um slice de bytes [u8] numa cstr (i8* NUL-terminada).
; * O resultado é alocado na arena atual (@loi_arena_ptr) e deve ser usado
; * dentro de um protect. 
define ptr @loi_slice_to_cstr(ptr %data, __SZ__ %len, i64 %line, i64 %column) {
entry:
  %len_is_max = icmp eq __SZ__ %len, -1
  br i1 %len_is_max, label %overflow_fail, label %compute_bytes

compute_bytes:
  %bytes = add __SZ__ %len, 1
  %buf = call ptr @loi_alloc(__SZ__ %bytes, i64 %line, i64 %column)
  %is_nonzero = icmp ne __SZ__ %len, 0
  br i1 %is_nonzero, label %copy, label %done

copy:
  call ptr @memcpy(ptr %buf, ptr %data, __SZ__ %len)
  br label %done

done:
  %null_ptr = getelementptr inbounds i8, ptr %buf, __SZ__ %len
  store i8 0, ptr %null_ptr
  ret ptr %buf

overflow_fail:
  %msg = getelementptr inbounds [26 x i8], ptr @.loi_slice_to_cstr_overflow, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %msg, i64 %line, i64 %column)
  unreachable
}

; Concatena dois slices do mesmo tipo de elemento num novo slice alocado
; * na arena atual. 
define %LoiSlice @loi_slice_concat(%LoiSlice %a, %LoiSlice %b, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %a_data = extractvalue %LoiSlice %a, 0
  %a_len = extractvalue %LoiSlice %a, 1
  %b_data = extractvalue %LoiSlice %b, 0
  %b_len = extractvalue %LoiSlice %b, 1
  %total = add __SZ__ %a_len, %b_len
  %len_overflow = icmp ugt __SZ__ %total, %a_len
  br i1 %len_overflow, label %overflow_fail, label %check_bytes

check_bytes:
  %elem_not_zero = icmp ne __SZ__ %element_size, 0
  br i1 %elem_not_zero, label %check_bytes_overflow, label %compute_bytes

check_bytes_overflow:
  %max_size = add __SZ__ -1, 0
  %max_div_elem = udiv __SZ__ %max_size, %element_size
  %bytes_overflow = icmp ugt __SZ__ %total, %max_div_elem
  br i1 %bytes_overflow, label %overflow_fail, label %compute_bytes

compute_bytes:
  %bytes = mul __SZ__ %total, %element_size
  %data = call ptr @loi_alloc(__SZ__ %bytes, i64 %line, i64 %column)
  %a_bytes = mul __SZ__ %a_len, %element_size
  %a_nonzero = icmp ne __SZ__ %a_len, 0
  br i1 %a_nonzero, label %copy_a, label %skip_a

copy_a:
  call ptr @memcpy(ptr %data, ptr %a_data, __SZ__ %a_bytes)
  br label %skip_a

skip_a:
  %b_nonzero = icmp ne __SZ__ %b_len, 0
  br i1 %b_nonzero, label %copy_b, label %skip_b

copy_b:
  %b_bytes = mul __SZ__ %b_len, %element_size
  %dest = getelementptr i8, ptr %data, __SZ__ %a_bytes
  call ptr @memcpy(ptr %dest, ptr %b_data, __SZ__ %b_bytes)
  br label %skip_b

skip_b:
  %with_data_s = insertvalue %LoiSlice undef, ptr %data, 0
  %result_s = insertvalue %LoiSlice %with_data_s, __SZ__ %total, 1
  ret %LoiSlice %result_s

overflow_fail:
  %msg = getelementptr inbounds [28 x i8], ptr @.loi_slice_concat_overflow, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %msg, i64 %line, i64 %column)
  unreachable
}

; Repete um slice n vezes num novo slice alocado na arena atual. 
define %LoiSlice @loi_slice_repeat(%LoiSlice %slice, __SZ__ %count, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %slice_data = extractvalue %LoiSlice %slice, 0
  %slice_len = extractvalue %LoiSlice %slice, 1
  %slice_is_zero = icmp eq __SZ__ %slice_len, 0
  %count_is_zero = icmp eq __SZ__ %count, 0
  %early_return = or i1 %slice_is_zero, %count_is_zero
  br i1 %early_return, label %zero_result, label %check_overflow

check_overflow:
  %elem_not_zero = icmp ne __SZ__ %element_size, 0
  br i1 %elem_not_zero, label %check_count_overflow, label %compute_total

check_count_overflow:
  %max_size = add __SZ__ -1, 0
  %max_div_elem = udiv __SZ__ %max_size, %element_size
  %count_overflow = icmp ugt __SZ__ %count, %max_div_elem
  br i1 %count_overflow, label %overflow_fail, label %compute_total

compute_total:
  %total = mul __SZ__ %slice_len, %count
  %bytes = mul __SZ__ %total, %element_size
  %data = call ptr @loi_alloc(__SZ__ %bytes, i64 %line, i64 %column)
  br label %done

overflow_fail:
  %msg = getelementptr inbounds [26 x i8], ptr @.loi_slice_repeat_overflow, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %msg, i64 %line, i64 %column)
  unreachable

zero_result:
  %zero_data = call ptr @loi_alloc(__SZ__ 0, i64 %line, i64 %column)
  %with_data_z = insertvalue %LoiSlice undef, ptr %zero_data, 0
  %result_z = insertvalue %LoiSlice %with_data_z, __SZ__ 0, 1
  ret %LoiSlice %result_z

done:
  %with_data_d = insertvalue %LoiSlice undef, ptr %data, 0
  %result_d = insertvalue %LoiSlice %with_data_d, __SZ__ %total, 1
  ret %LoiSlice %result_d
}

define ptr @loi_index(%LoiSlice %slice, __SZ__ %index, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %length = extractvalue %LoiSlice %slice, 1
  %outside = icmp uge __SZ__ %index, %length
  br i1 %outside, label %fail, label %ok

fail:
  %message = getelementptr inbounds [26 x i8], ptr @.loi_index_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

ok:
  %data = extractvalue %LoiSlice %slice, 0
  %offset = mul __SZ__ %index, %element_size
  %pointer = getelementptr i8, ptr %data, __SZ__ %offset
  ret ptr %pointer
}

define i1 @loi_slice_eq(%LoiSlice %left, %LoiSlice %right) {
entry:
  %left_len = extractvalue %LoiSlice %left, 1
  %right_len = extractvalue %LoiSlice %right, 1
  %same = icmp eq __SZ__ %left_len, %right_len
  br i1 %same, label %bytes, label %false

bytes:
  %empty = icmp eq __SZ__ %left_len, 0
  br i1 %empty, label %true, label %compare

compare:
  %left_data = extractvalue %LoiSlice %left, 0
  %right_data = extractvalue %LoiSlice %right, 0
  %cmp = call i32 @memcmp(ptr %left_data, ptr %right_data, __SZ__ %left_len)
  %equal = icmp eq i32 %cmp, 0
  br label %done

true:
  br label %done

false:
  br label %done

done:
  %result = phi i1 [ false, %false ], [ true, %true ], [ %equal, %compare ]
  ret i1 %result
}

define %LoiSlice @loi_view(%LoiSlice %source, __SZ__ %start, __SZ__ %end, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %length = extractvalue %LoiSlice %source, 1
  %ordered = icmp ule __SZ__ %start, %end
  %bounded = icmp ule __SZ__ %end, %length
  %valid = and i1 %ordered, %bounded
  br i1 %valid, label %ok, label %fail

fail:
  %message = getelementptr inbounds [25 x i8], ptr @.loi_view_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

ok:
  %data = extractvalue %LoiSlice %source, 0
  %skip = mul __SZ__ %start, %element_size
  %pointer = getelementptr i8, ptr %data, __SZ__ %skip
  %view_len = sub __SZ__ %end, %start
  %with_data = insertvalue %LoiSlice undef, ptr %pointer, 0
  %result = insertvalue %LoiSlice %with_data, __SZ__ %view_len, 1
  ret %LoiSlice %result
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace("mul i32 %next.capacity, 24", "mul i32 %next.capacity, 12");
    }
    s
}

