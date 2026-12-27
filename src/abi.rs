//! C ABI classification for records passed by value to `extern flow`s.
//!
//! LLVM does not perform the platform C ABI lowering for aggregate arguments
//! and return values: the frontend has to spell the coerced register types (for
//! example `{ i32, i32 }` becomes `i64` on x86_64 and `i64` on AArch64, while
//! `{ f32, f32 }` becomes `<2 x float>` on x86_64 and `[2 x float]
//! alignstack(8)` on AArch64). Emitting the natural struct type instead
//! silently miscompiles calls into C code, so the LLVM backend uses this module
//! to lower the flat, scalar-only records produced by the binding generator.
//!
//! The rules implemented here mirror clang for the two native 64-bit targets
//! Loi supports. Records that need padding-sensitive classification (packed or
//! over-aligned shapes, unions, slices, nested unions) are rejected by the
//! caller and continue to use the C shim, which is always ABI-correct.

/// Native calling convention family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    /// Windows x64 uses the Microsoft x64 calling convention, distinct from
    /// the System V rules used on Linux/macOS.
    X86_64Windows,
    Aarch64,
}

/// Whether a scalar leaf is passed in an integer or a floating-point register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldClass {
    Integer,
    Float,
}

/// One scalar leaf of a record, at its byte offset in the C layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub offset: u32,
    pub size: u32,
    pub class: FieldClass,
}

impl Field {
    fn overlaps(&self, start: u32, end: u32) -> bool {
        self.offset < end && self.offset + self.size > start
    }
}

/// How a register piece is loaded from a spilled record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Load {
    /// Load an `iN` covering exactly these bytes.
    Int(u32),
    /// Load a single `float`.
    F32,
    /// Load a single `double`.
    F64,
    /// Load a `<n x float>` vector (`n >= 2`).
    VecF32(u32),
}

impl Load {
    /// LLVM type text used by `load` and `store`.
    pub fn llvm(&self) -> String {
        match self {
            Load::Int(bytes) => format!("i{}", bytes * 8),
            Load::F32 => "float".to_string(),
            Load::F64 => "double".to_string(),
            Load::VecF32(count) => format!("<{count} x float>"),
        }
    }
}

/// One ABI register value belonging to a record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// Byte offset of the piece inside the record.
    pub offset: u32,
    /// Number of bytes covered by the piece.
    pub size: u32,
    /// Type used to load the piece from (or store it into) memory.
    pub load: Load,
    /// Type text used in the declaration and call, including attributes.
    pub call: String,
}

/// How a record parameter crosses the ABI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Param {
    /// One operand per register piece (x86_64).
    Direct(Vec<Piece>),
    /// AArch64 non-HFA record of at most 8 bytes: load `iN`, zero-extend to
    /// the `i64` register.
    Int8 { size: u32 },
    /// AArch64 non-HFA record of 9..=16 bytes: build a zeroed `[2 x i64]`.
    Int16 { size: u32 },
    /// AArch64 homogeneous floating aggregate: `[n x float|double]
    /// alignstack(8)`.
    Hfa { element_size: u32, count: u32 },
    /// Passed by reference. `byval` is used on x86_64; AArch64 relies on the
    /// caller's temporary copy and uses a plain pointer.
    Indirect { byval: bool },
}

/// How a record return value crosses the ABI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ret {
    /// The natural struct type is already the ABI value (AArch64 HFA).
    Struct,
    /// A single register value.
    Piece(Piece),
    /// x86_64 two-register return, spelled `{ a, b }` in IR.
    Pair { first: Piece, second: Piece },
    /// AArch64 non-HFA record of 9..=16 bytes, returned as `[2 x i64]`.
    Int16 { size: u32 },
    /// Returned through a caller-provided `sret` pointer.
    Indirect,
}

/// ABI description of one record type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AggregateAbi {
    pub size: u32,
    pub align: u32,
    pub param: Param,
    pub ret: Ret,
}

/// Classify a flat scalar record for the given target.
pub fn classify(
    arch: Arch,
    size: u32,
    align: u32,
    fields: &[Field],
) -> Result<AggregateAbi, String> {
    if size == 0 {
        return Err("zero-sized records have no C ABI".to_string());
    }
    if align == 0 || !align.is_power_of_two() {
        return Err(format!("invalid record alignment {align}"));
    }
    match arch {
        Arch::X86_64 => classify_x86_64(size, align, fields),
        Arch::X86_64Windows => classify_windows_x64(size, align, fields),
        Arch::Aarch64 => classify_aarch64(size, align, fields),
    }
}

fn classify_x86_64(size: u32, align: u32, fields: &[Field]) -> Result<AggregateAbi, String> {
    if size > 16 {
        return Ok(AggregateAbi {
            size,
            align,
            param: Param::Indirect { byval: true },
            ret: Ret::Indirect,
        });
    }

    let eightbytes = size.div_ceil(8);
    let mut pieces = Vec::with_capacity(eightbytes as usize);
    for index in 0..eightbytes {
        let start = index * 8;
        let end = (start + 8).min(size);
        let bytes = end - start;
        let mut integer = false;
        let mut f32_count = 0u32;
        let mut f64_count = 0u32;
        for field in fields.iter().filter(|field| field.overlaps(start, end)) {
            match field.class {
                FieldClass::Integer => integer = true,
                FieldClass::Float if field.size == 4 => f32_count += 1,
                FieldClass::Float if field.size == 8 => f64_count += 1,
                FieldClass::Float => {
                    return Err("aggregate contains an unsupported float width".to_string());
                }
            }
        }

        let piece = if integer || (f32_count == 0 && f64_count == 0) {
            let width = bytes * 8;
            Piece {
                offset: start,
                size: bytes,
                load: Load::Int(bytes),
                call: format!("i{width}"),
            }
        } else if f64_count > 0 {
            if f32_count > 0 || f64_count != 1 || bytes != 8 {
                return Err("mixed or padded floating aggregate requires a C shim".to_string());
            }
            Piece {
                offset: start,
                size: bytes,
                load: Load::F64,
                call: "double".to_string(),
            }
        } else if f32_count == 1 && bytes == 4 {
            Piece {
                offset: start,
                size: bytes,
                load: Load::F32,
                call: "float".to_string(),
            }
        } else if f32_count >= 2 && bytes == f32_count * 4 {
            Piece {
                offset: start,
                size: bytes,
                load: Load::VecF32(f32_count),
                call: format!("<{f32_count} x float>"),
            }
        } else {
            return Err("padded floating aggregate requires a C shim".to_string());
        };
        pieces.push(piece);
    }

    let ret = match pieces.as_slice() {
        [piece] => Ret::Piece(piece.clone()),
        [first, second] => Ret::Pair {
            first: first.clone(),
            second: second.clone(),
        },
        _ => return Err("x86_64 record needs more than two register pieces".to_string()),
    };
    Ok(AggregateAbi {
        size,
        align,
        param: Param::Direct(pieces),
        ret,
    })
}

/// Microsoft x64 ABI: only aggregates of exactly 1, 2, 4 or 8 bytes are
/// passed/returned in a single integer register (clang lowers 3, 5, 6 and 7
/// byte records to pointer parameters and `sret` returns). Larger or odd-sized
/// aggregates go by reference (caller copy, no `byval`). No vector registers
/// are used for aggregates.
fn classify_windows_x64(size: u32, align: u32, _fields: &[Field]) -> Result<AggregateAbi, String> {
    if size == 0 {
        return Err("zero-sized records have no C ABI".to_string());
    }
    if matches!(size, 1 | 2 | 4 | 8) {
        let width = size * 8;
        let piece = Piece {
            offset: 0,
            size,
            load: Load::Int(size),
            call: format!("i{width}"),
        };
        return Ok(AggregateAbi {
            size,
            align,
            param: Param::Direct(vec![piece.clone()]),
            ret: Ret::Piece(piece),
        });
    }
    Ok(AggregateAbi {
        size,
        align,
        param: Param::Indirect { byval: false },
        ret: Ret::Indirect,
    })
}

fn classify_aarch64(size: u32, align: u32, fields: &[Field]) -> Result<AggregateAbi, String> {
    let hfa = homogeneous(&fields);
    if let Some((element_size, count)) = hfa
        && count <= 4
    {
        return Ok(AggregateAbi {
            size,
            align,
            param: Param::Hfa {
                element_size,
                count,
            },
            ret: Ret::Struct,
        });
    }

    if size > 16 {
        return Ok(AggregateAbi {
            size,
            align,
            param: Param::Indirect { byval: false },
            ret: Ret::Indirect,
        });
    }

    if size <= 8 {
        return Ok(AggregateAbi {
            size,
            align,
            param: Param::Int8 { size },
            ret: Ret::Piece(Piece {
                offset: 0,
                size,
                load: Load::Int(size),
                call: format!("i{}", size * 8),
            }),
        });
    }

    Ok(AggregateAbi {
        size,
        align,
        param: Param::Int16 { size },
        ret: Ret::Int16 { size },
    })
}

/// Detect an AArch64 homogeneous floating-point aggregate.
fn homogeneous(fields: &[Field]) -> Option<(u32, u32)> {
    let first = fields.first()?;
    if first.class != FieldClass::Float {
        return None;
    }
    let element_size = first.size;
    if element_size != 4 && element_size != 8 {
        return None;
    }
    if fields
        .iter()
        .all(|field| field.class == FieldClass::Float && field.size == element_size)
    {
        Some((element_size, fields.len() as u32))
    } else {
        None
    }
}

/// The native ABI family of the host the IR will be compiled for. The LLVM
/// backend emits untargeted IR for `LlvmTarget::Native`, so the host clang picks
/// the same convention.
pub fn native_arch() -> Result<Arch, String> {
    if cfg!(target_arch = "x86_64") {
        Ok(if cfg!(target_os = "windows") {
            Arch::X86_64Windows
        } else {
            Arch::X86_64
        })
    } else if cfg!(target_arch = "aarch64") {
        Ok(Arch::Aarch64)
    } else {
        Err("aggregate extern flows require a C shim on this architecture".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(offset: u32, size: u32) -> Field {
        Field {
            offset,
            size,
            class: FieldClass::Integer,
        }
    }

    fn float(offset: u32, size: u32) -> Field {
        Field {
            offset,
            size,
            class: FieldClass::Float,
        }
    }

    #[test]
    fn x86_64_integer_pairs_are_coerced_to_a_single_register() {
        let abi = classify(Arch::X86_64, 8, 4, &[int(0, 4), int(4, 4)]).unwrap();
        assert_eq!(
            abi.param,
            Param::Direct(vec![Piece {
                offset: 0,
                size: 8,
                load: Load::Int(8),
                call: "i64".to_string(),
            }])
        );
        assert_eq!(
            abi.ret,
            Ret::Piece(Piece {
                offset: 0,
                size: 8,
                load: Load::Int(8),
                call: "i64".to_string(),
            })
        );
    }

    #[test]
    fn x86_64_float_pairs_use_a_vector() {
        let abi = classify(Arch::X86_64, 8, 4, &[float(0, 4), float(4, 4)]).unwrap();
        assert_eq!(
            abi.param,
            Param::Direct(vec![Piece {
                offset: 0,
                size: 8,
                load: Load::VecF32(2),
                call: "<2 x float>".to_string(),
            }])
        );
    }

    #[test]
    fn x86_64_double_pairs_use_two_registers() {
        let abi = classify(Arch::X86_64, 16, 8, &[float(0, 8), float(8, 8)]).unwrap();
        assert!(matches!(
            abi.ret,
            Ret::Pair { ref first, ref second }
                if first.call == "double" && second.call == "double"
        ));
    }

    #[test]
    fn x86_64_large_records_are_indirect_with_byval() {
        let abi = classify(Arch::X86_64, 24, 8, &[int(0, 8), int(8, 8), int(16, 8)]).unwrap();
        assert_eq!(abi.param, Param::Indirect { byval: true });
        assert_eq!(abi.ret, Ret::Indirect);
    }

    #[test]
    fn aarch64_hfa_is_passed_as_an_array_and_returned_as_a_struct() {
        let abi = classify(
            Arch::Aarch64,
            12,
            4,
            &[float(0, 4), float(4, 4), float(8, 4)],
        )
        .unwrap();
        assert_eq!(
            abi.param,
            Param::Hfa {
                element_size: 4,
                count: 3
            }
        );
        assert_eq!(abi.ret, Ret::Struct);
    }

    #[test]
    fn aarch64_small_integer_records_use_i64_registers() {
        let abi = classify(Arch::Aarch64, 3, 1, &[int(0, 1), int(1, 1), int(2, 1)]).unwrap();
        assert_eq!(abi.param, Param::Int8 { size: 3 });
        assert!(matches!(
            abi.ret,
            Ret::Piece(Piece { ref call, .. }) if call == "i24"
        ));
    }

    #[test]
    fn aarch64_medium_records_use_two_i64_registers() {
        let abi = classify(Arch::Aarch64, 12, 4, &[int(0, 4), int(4, 4), int(8, 4)]).unwrap();
        assert_eq!(abi.param, Param::Int16 { size: 12 });
        assert_eq!(abi.ret, Ret::Int16 { size: 12 });
    }

    #[test]
    fn windows_x64_small_aggregates_use_a_single_integer_register() {
        let abi = classify(Arch::X86_64Windows, 8, 8, &[int(0, 4), int(4, 4)]).unwrap();
        assert_eq!(
            abi.param,
            Param::Direct(vec![Piece {
                offset: 0,
                size: 8,
                load: Load::Int(8),
                call: "i64".to_string(),
            }])
        );
        assert!(matches!(abi.ret, Ret::Piece(_)));
    }

    #[test]
    fn windows_x64_large_aggregates_go_by_reference() {
        let abi = classify(
            Arch::X86_64Windows,
            12,
            4,
            &[int(0, 4), int(4, 4), int(8, 4)],
        )
        .unwrap();
        assert_eq!(abi.param, Param::Indirect { byval: false });
        assert_eq!(abi.ret, Ret::Indirect);
    }

    #[test]
    fn aarch64_large_records_are_passed_by_plain_pointer() {
        let abi = classify(Arch::Aarch64, 24, 8, &[int(0, 8), int(8, 8), int(16, 8)]).unwrap();
        assert_eq!(abi.param, Param::Indirect { byval: false });
        assert_eq!(abi.ret, Ret::Indirect);
    }
}
