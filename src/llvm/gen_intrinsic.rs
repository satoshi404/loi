use super::*;
impl<'a> Emitter<'a> {
    pub(crate) fn gen_intrinsic(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        span: &Span,
    ) -> Result<String, String> {
        match name {
                        "addr_of" => self.gen_intrinsic_addr_of(name, args, type_args, span),
                        "ptr_of" | "slice_ptr" => self.gen_intrinsic_ptr_of(name, args, type_args, span),
                        "deref" => self.gen_intrinsic_deref(name, args, type_args, span),
                        "ptr_offset" => self.gen_intrinsic_ptr_offset(name, args, type_args, span),
                        "ptr_is_null" => self.gen_intrinsic_ptr_is_null(name, args, type_args, span),
                        "ptr_null" => self.gen_intrinsic_ptr_null(name, args, type_args, span),
                        "ptr_cast" => self.gen_intrinsic_ptr_cast(name, args, type_args, span),
                        "sizeof" => self.gen_intrinsic_sizeof(name, args, type_args, span),
                        "alignof" => self.gen_intrinsic_alignof(name, args, type_args, span),
                        "zeroed" => self.gen_intrinsic_zeroed(name, args, type_args, span),
                        "callback" => self.gen_intrinsic_callback(name, args, type_args, span),
                        "print" | "eprint" => self.gen_intrinsic_print(name, args, type_args, span),
                        "assert_eq" => self.gen_intrinsic_assert_eq(name, args, type_args, span),
                        "panic" => self.gen_intrinsic_panic(name, args, type_args, span),
                        "len" => self.gen_intrinsic_len(name, args, type_args, span),
                        "view" => self.gen_intrinsic_view(name, args, type_args, span),
                        "print_int" => self.gen_intrinsic_print_int(name, args, type_args, span),
                        "print_float" => self.gen_intrinsic_print_float(name, args, type_args, span),
                        "printf" => self.gen_intrinsic_printf(name, args, type_args, span),
                        "read_line" => self.gen_intrinsic_read_line(name, args, type_args, span),
                        "read_stdin" => self.gen_intrinsic_read_stdin(name, args, type_args, span),
                        "read_file" => self.gen_intrinsic_read_file(name, args, type_args, span),
                        "write_file" => self.gen_intrinsic_write_file(name, args, type_args, span),
                        "sqrt" | "floor" | "ceil" | "fabs" | "pow" | "fmod" => self.gen_intrinsic_sqrt(name, args, type_args, span),
                        "clock_time" => self.gen_intrinsic_clock_time(name, args, type_args, span),
                        "sleep_ms" => self.gen_intrinsic_sleep_ms(name, args, type_args, span),
                        "format" | "fmt::" => self.gen_intrinsic_format(name, args, type_args, span),
            _ => Err(format!("LLVM backend does not support intrinsic '{name}'")),
        }
    }
}
