use super::*;

pub(crate) const SUPPORTED_INTRINSICS: &[&str] = &[
    "callback",
    "print",
    "eprint",
    "panic",
    "print_int",
    "print_float",
    "printf",
    "format",
    "fmt::",
    "read_line",
    "read_stdin",
    "read_file",
    "write_file",
    "len",
    "view",
    "sqrt",
    "floor",
    "ceil",
    "fabs",
    "pow",
    "fmod",
    "clock_time",
    "sleep_ms",
    "assert_eq",
    "addr_of",
    "deref",
    "ptr_offset",
    "ptr_is_null",
    "ptr_null",
    "ptr_of",
    "slice_ptr",
    "zeroed",
];

pub(crate) fn is_signed(ty: &Ty) -> bool {
    matches!(ty, Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64 | Ty::IntLiteral)
}

/// Bit width of an integer Loi type (booleans are not counted: their shifts
/// are rejected elsewhere).
pub(crate) fn int_bits(ty: &Ty) -> Option<usize> {
    match ty {
        Ty::I8 | Ty::U8 => Some(8),
        Ty::I16 | Ty::U16 => Some(16),
        Ty::I32 | Ty::U32 | Ty::IntLiteral => Some(32),
        Ty::I64 | Ty::U64 => Some(64),
        _ => None,
    }
}

/// The most negative value of a signed type, in LLVM integer syntax.
pub(crate) fn signed_min(ty: &Ty) -> Option<&'static str> {
    match ty {
        Ty::I8 => Some("-128"),
        Ty::I16 => Some("-32768"),
        Ty::I32 | Ty::IntLiteral => Some("-2147483648"),
        Ty::I64 => Some("-9223372036854775808"),
        _ => None,
    }
}

pub(crate) fn op_to_binary(op: AssignOp) -> BinaryOp {
    match op {
        AssignOp::Add => BinaryOp::Add,
        AssignOp::Sub => BinaryOp::Sub,
        AssignOp::Mul => BinaryOp::Mul,
        AssignOp::Div => BinaryOp::Div,
        AssignOp::Mod => BinaryOp::Mod,
        AssignOp::BitAnd => BinaryOp::BitAnd,
        AssignOp::BitOr => BinaryOp::BitOr,
        AssignOp::BitXor => BinaryOp::BitXor,
        AssignOp::Shl => BinaryOp::Shl,
        AssignOp::Shr => BinaryOp::Shr,
        AssignOp::Assign => BinaryOp::Add,
    }
}

pub(crate) fn sanitize(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// LLVM local type identifiers cannot contain `::`, which qualified imports
/// use in their Loi names. Mirror the C11 `loi_t_` prefix so both backends have
/// a stable, collision-free spelling for each shape.
pub(crate) fn llvm_type_name(name: &str) -> String {
    format!("%loi_t_{}", sanitize(name))
}

/// Fold a negative integer literal into an LLVM constant of the expected
/// signed width. Returns `None` if the literal is malformed or out of range.
pub(crate) fn negative_int_literal(text: &str, ty: &Ty) -> Option<String> {
    let cleaned = text.replace('_', "");
    // Unquoted compile-time values carry their sign in the text, while source
    // negation wraps a positive magnitude. In both cases the folded constant is
    // the negation of the magnitude after stripping an optional leading '-'.
    let magnitude = cleaned.strip_prefix('-').unwrap_or(cleaned.as_str());
    let (radix, digits) = if let Some(rest) = magnitude
        .strip_prefix("0x")
        .or_else(|| magnitude.strip_prefix("0X"))
    {
        (16, rest)
    } else if let Some(rest) = magnitude
        .strip_prefix("0b")
        .or_else(|| magnitude.strip_prefix("0B"))
    {
        (2, rest)
    } else {
        (10, magnitude)
    };
    let parsed = i128::from_str_radix(digits, radix).ok()?;
    let value = parsed.checked_neg()?;
    let bits = match ty {
        Ty::I8 => 8,
        Ty::I16 => 16,
        Ty::I32 | Ty::IntLiteral => 32,
        Ty::I64 => 64,
        _ => return None,
    };
    let min = -(1i128 << (bits - 1));
    let max = (1i128 << (bits - 1)) - 1;
    if value < min || value > max {
        return None;
    }
    Some(value.to_string())
}

pub(crate) fn int_literal(text: &str, ty: &Ty) -> Result<String, String> {
    let text = text.replace('_', "");
    // Unquoting a compile-time integer can produce a signed literal directly,
    // unlike the parser which wraps it in a unary negation. Accept that form so
    // `splice require_range(-40, ...)` lowers to the same IR as `-40` in source.
    if text.starts_with('-')
        && let Some(negative) = negative_int_literal(&text, ty)
    {
        return Ok(negative);
    }
    let value = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u128::from_str_radix(hex, 16)
    } else if let Some(binary) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        u128::from_str_radix(binary, 2)
    } else {
        text.parse::<u128>()
    }
    .map_err(|_| format!("LLVM backend could not parse integer literal '{text}'"))?;
    Ok(value.to_string())
}

/// LLVM requires a decimal point in the mantissa even when an exponent is
/// present: `1e-6` is parsed as an integer constant, while `1.0e-6` is valid.
pub(crate) fn normalize_float_text(text: String) -> String {
    if let Some(position) = text.find(['e', 'E']) {
        if !text[..position].contains('.') {
            let mut normalized = text;
            normalized.insert_str(position, ".0");
            return normalized;
        }
        return text;
    }
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

pub(crate) fn float_literal(text: &str, ty: &Ty) -> String {
    let text = text.replace('_', "");
    if *ty == Ty::F32 {
        return text
            .parse::<f32>()
            .map(|value| format!("0x{:016X}", (value as f64).to_bits()))
            .unwrap_or_else(|_| normalize_float_text(text.clone()));
    }
    let parsed = text
        .parse::<f64>()
        .map(|value| format!("{value:?}"))
        .unwrap_or(text.clone());
    normalize_float_text(parsed)
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        match byte {
            b'"' => out.push_str("\\22"),
            b'\\' => out.push_str("\\5C"),
            b'\n' => out.push_str("\\0A"),
            b'\r' => out.push_str("\\0D"),
            b'\t' => out.push_str("\\09"),
            0x20..=0x7E => out.push(*byte as char),
            other => out.push_str(&format!("\\{other:02X}")),
        }
    }
    out.push_str("\\00");
    out
}

pub(crate) fn declare_float_helper_decls() -> String {
    "@.loi_float_fmt = internal constant [5 x i8] c\"%.*g\\00\"\n".to_string()
}

pub(crate) fn loi_print_float_helper(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"define void @loi_print_float(double %value) {
entry:
  %buf = alloca [32 x i8]
  %precision = alloca i32
  store i32 1, ptr %precision
  br label %loop

loop:
  %prec = load i32, ptr %precision
  %within = icmp ule i32 %prec, 17
  br i1 %within, label %body, label %fallback

body:
  %fmt = getelementptr inbounds [5 x i8], ptr @.loi_float_fmt, i64 0, i64 0
  %bufptr = getelementptr inbounds [32 x i8], ptr %buf, i64 0, i64 0
  %written = call i32 (ptr, __SZ__, ptr, ...) @snprintf(ptr %bufptr, __SZ__ 32, ptr %fmt, i32 %prec, double %value)
  %parsed = call double @strtod(ptr %bufptr, ptr null)
  %same = fcmp oeq double %parsed, %value
  br i1 %same, label %done, label %next

next:
  %incremented = add i32 %prec, 1
  store i32 %incremented, ptr %precision
  br label %loop

fallback:
  %final = getelementptr inbounds [32 x i8], ptr %buf, i64 0, i64 0
  %stdout = call ptr @loi_stream(i32 1)
  call i32 @fputs(ptr %final, ptr %stdout)
  ret void

done:
  %donebuf = getelementptr inbounds [32 x i8], ptr %buf, i64 0, i64 0
  %donestream = call ptr @loi_stream(i32 1)
  call i32 @fputs(ptr %donebuf, ptr %donestream)
  ret void
}

declare double @strtod(ptr, ptr)
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
    }
    s
}

/// POSIX millisecond sleep. The helper mirrors `nanosleep` retries from the
/// C11 runtime so LLVM builds do not need a C shim for the clock package.
pub(crate) fn loi_sleep_ms_helper(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
%LoiTimespec = type { i64, __LG__ }

declare i32 @nanosleep(ptr, ptr)

define void @loi_sleep_ms(i32 %millis) {
entry:
  %negative = icmp slt i32 %millis, 0
  br i1 %negative, label %done, label %setup

setup:
  %ms64 = sext i32 %millis to i64
  %seconds = sdiv i64 %ms64, 1000
  %remainder = srem i64 %ms64, 1000
  %nanos64 = mul i64 %remainder, 1000000
__NANOS_CONVERT__
  %request = alloca %LoiTimespec, align 8
  %remaining = alloca %LoiTimespec, align 8
  %sec_ptr = getelementptr %LoiTimespec, ptr %request, i32 0, i32 0
  store i64 %seconds, ptr %sec_ptr, align 8
  %nsec_ptr = getelementptr %LoiTimespec, ptr %request, i32 0, i32 1
  store __LG__ %nanos, ptr %nsec_ptr
  br label %loop

loop:
  %status = call i32 @nanosleep(ptr %request, ptr %remaining)
  %finished = icmp eq i32 %status, 0
  br i1 %finished, label %done, label %resume

resume:
  %rest_sec_ptr = getelementptr %LoiTimespec, ptr %remaining, i32 0, i32 0
  %rest_sec = load i64, ptr %rest_sec_ptr, align 8
  %rest_nsec_ptr = getelementptr %LoiTimespec, ptr %remaining, i32 0, i32 1
  %rest_nsec = load __LG__, ptr %rest_nsec_ptr
  store i64 %rest_sec, ptr %sec_ptr, align 8
  store __LG__ %rest_nsec, ptr %nsec_ptr
  br label %loop

done:
  ret void
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__LG__", lg);
    if lg == "i32" {
        s = s.replace("__NANOS_CONVERT__", "  %nanos = trunc i64 %nanos64 to i32");
    } else {
        s = s.replace("__NANOS_CONVERT__", "  %nanos = add i64 %nanos64, 0");
    }
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
    }
    s
}

