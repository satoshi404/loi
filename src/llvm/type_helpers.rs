use super::*;
impl<'a> Emitter<'a> {
    pub(crate) fn ast_type(&self, ty: &Type) -> Result<Ty, String> {
        match ty {
            Type::Named(name, _) => {
                if name == "void" {
                    Ok(Ty::Void)
                } else if let Some(ty) = Ty::from_name(name) {
                    Ok(ty)
                } else if name == "callback" {
                    self.validate_type(ty)?;
                    Ok(Ty::Callback(CallbackSig::fixed()))
                } else if name == "cstr" {
                    self.validate_type(ty)?;
                    Ok(Ty::CStr)
                } else if self.shapes.contains_key(name) {
                    self.validate_type(ty)?;
                    Ok(Ty::Named(name.clone()))
                } else if self.marks.contains_key(name) {
                    self.validate_type(ty)?;
                    Ok(Ty::Mark(name.clone()))
                } else if self.opaques.contains(name) {
                    self.validate_type(ty)?;
                    Ok(Ty::Opaque(name.clone()))
                } else if self.choices.contains_key(name) {
                    self.validate_choice(name)?;
                    Ok(Ty::Choice(name.clone()))
                } else {
                    self.validate_type(ty)?;
                    Ok(Ty::Error)
                }
            }
            Type::Slice(element, _) => {
                self.validate_slice_element(element)?;
                Ok(Ty::Slice(Box::new(self.ast_type(element)?)))
            }
            Type::Never(_) => Ok(Ty::Never),
            Type::Array(array) => {
                self.validate_type(&array.element)?;
                Ok(Ty::Array(
                    Box::new(self.ast_type(&array.element)?),
                    Self::const_int(&*array.size).unwrap_or(0) as u64,
                ))
            }
            Type::Generic(name, args, _) if name == "ptr" => {
                if args.len() != 1 {
                    return Err(
                        "LLVM backend: 'ptr' requires exactly one type argument".to_string()
                    );
                }
                self.validate_type(ty)?;
                Ok(Ty::Ptr(Box::new(self.ast_type(&args[0])?)))
            }
            Type::Generic(_, _, _) => self.validate_type(ty).map(|()| Ty::Error),
            Type::Callback { params, result, .. } => {
                let sig = self.callback_sig(params, result.as_deref())?;
                self.validate_callback_signature(&sig)?;
                Ok(Ty::Callback(sig))
            }
        }
    }
    /// Payload backing layout for a choice. The C11 backend uses a union whose
    /// alignment is the largest payload alignment; an integer array with that
    /// element width gives LLVM the same size and alignment.
    pub(crate) fn choice_layout(&self, name: &str) -> Result<ChoiceLayout, String> {
        let info = self
            .choices
            .get(name)
            .ok_or_else(|| format!("LLVM backend could not resolve choice '{name}'"))?;
        let mut max_size = 1i64;
        let mut max_align = 1i64;
        for variant in &info.variants {
            let Some(payload) = &variant.ty else {
                continue;
            };
            let ty = self.ast_type(payload)?;
            let (size, alignment) = self.value_layout(&ty, &mut Vec::new())?;
            max_size = max_size.max(size);
            max_align = max_align.max(alignment);
        }
        let alignment = max_align.max(4);
        let words = (max_size + alignment - 1) / alignment;
        let align_bits = (alignment * 8) as u32;
        Ok(ChoiceLayout {
            backing: format!("[{words} x i{align_bits}]"),
            element: format!("i{align_bits}"),
            words,
        })
    }
    pub(crate) fn llvm_type(&self, ty: &Ty) -> Result<String, String> {
        match ty {
            Ty::I8 | Ty::U8 => Ok("i8".to_string()),
            Ty::I16 | Ty::U16 => Ok("i16".to_string()),
            Ty::I32 | Ty::U32 | Ty::IntLiteral => Ok("i32".to_string()),
            Ty::I64 | Ty::U64 => Ok("i64".to_string()),
            Ty::Bool => Ok("i1".to_string()),
            Ty::F32 => Ok("float".to_string()),
            Ty::F64 | Ty::FloatLiteral => Ok("double".to_string()),
            Ty::Void => Ok("void".to_string()),
            Ty::Never => Ok("void".to_string()),
            Ty::CStr => Ok("ptr".to_string()),
            // `opaque` handles are foreign pointers in the C11 ABI.
            Ty::Opaque(_) => Ok("ptr".to_string()),
            // Raw pointers use LLVM's opaque pointer type; the pointee only
            // matters for indexing and load/store typing.
            Ty::Ptr(_) | Ty::Task(_) => Ok("ptr".to_string()),
            // Marks are payload-free tags; C11 emits them as `uint32_t`.
            Ty::Mark(_) => Ok("i32".to_string()),
            Ty::Named(name) if self.shapes.contains_key(name) => Ok(llvm_type_name(name)),
            Ty::Choice(name) => Ok(llvm_type_name(name)),
            Ty::Slice(_) => Ok("%LoiSlice".to_string()),
            Ty::Array(element, size) => Ok(format!("[{size} x {}]", self.llvm_type(element)?)),
            // Callback signatures are checked separately; the LLVM ABI is the
            // same opaque function pointer used by the C11 backend.
            Ty::Callback(_) => Ok("ptr".to_string()),
            other => Err(format!("LLVM backend does not support type '{other}'")),
        }
    }
    pub(crate) fn global_type(&self, name: &str) -> Result<Ty, String> {
        let decl = self
            .globals
            .get(name)
            .ok_or_else(|| format!("LLVM backend could not resolve global '{name}'"))?;
        if let Some(ty) = &decl.ty {
            return self.ast_type(ty);
        }
        if let Ok(ty) = self.infer(&decl.value, None) {
            return Ok(ty.concretize());
        }
        use crate::const_eval::ConstValue;
        Ok(match self.global_values.get(name) {
            Some(ConstValue::Float(_)) => Ty::F64,
            Some(ConstValue::Bool(_)) => Ty::Bool,
            Some(ConstValue::String(_)) => Ty::Slice(Box::new(Ty::U8)),
            Some(ConstValue::CStr(_)) => Ty::CStr,
            Some(ConstValue::Slice { element, .. }) => Ty::Slice(Box::new(element.clone())),
            Some(ConstValue::Array { element, values }) => {
                Ty::Array(Box::new(element.clone()), values.len() as u64)
            }
            Some(ConstValue::Mark { name, .. }) => Ty::Mark(name.clone()),
            Some(ConstValue::Shape { name, .. }) => Ty::Named(name.clone()),
            Some(ConstValue::Choice { name, .. }) => Ty::Choice(name.clone()),
            _ => Ty::I32,
        })
    }
    pub(crate) fn shape_decl(&self, name: &str) -> Option<&InterfaceDecl> {
        self.program.items.iter().find_map(|item| match item {
            Item::Interface(decl) if decl.name == name => Some(decl),
            _ => None,
        })
    }
    /// Natural `(size, alignment)` of a shape without its own `align`
    /// attribute. Nested shapes and choices keep their declared attributes.
    pub(crate) fn natural_shape_layout(&self, name: &str, packed: bool) -> Result<(i64, i64), String> {
        let fields = self
            .shapes
            .get(name)
            .cloned()
            .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
        let mut size = 0;
        let mut alignment = 1;
        for (_, field_type) in fields {
            let field = self.ast_type(&field_type)?;
            let (field_size, field_alignment) = self.value_layout(&field, &mut Vec::new())?;
            if packed {
                size += field_size;
            } else {
                size = Self::align_up(size, field_alignment);
                size += field_size;
                alignment = alignment.max(field_alignment);
            }
        }
        if packed {
            alignment = 1;
        }
        Ok((Self::align_up(size, alignment), alignment))
    }
    /// LLVM type with size zero and alignment `align`, used to raise a struct's
    /// alignment without adding bytes.
    pub(crate) fn zero_aligned_type(align: i64) -> String {
        if align <= 8 {
            format!("[0 x i{}]", align * 8)
        } else {
            format!("[0 x <{} x i64>]", align / 8)
        }
    }
    /// Minimum alignment declared by `with { align: N }` on a shape or choice.
    pub(crate) fn declared_type_alignment(&self, name: &str) -> Option<i64> {
        self.program.items.iter().find_map(|item| match item {
            Item::Interface(decl) if decl.name == name => decl
                .with_attrs
                .as_ref()
                .and_then(|attrs| attrs.int_attr("align")),
            Item::Choice(decl) if decl.name == name => decl
                .with_attrs
                .as_ref()
                .and_then(|attrs| attrs.int_attr("align")),
            _ => None,
        })
    }
    pub(crate) fn type_alignment(&self, ty: &Ty) -> Option<i64> {
        match ty {
            Ty::Named(name) => self.declared_type_alignment(name),
            Ty::Choice(name) => self.declared_type_alignment(name),
            _ => None,
        }
    }
    /// Append `, align N` to every `alloca` of a type that declares a minimum
    /// alignment. LLVM has no type-level alignment attribute, so the alignment
    /// has to be attached to each allocation and global instead.
    pub(crate) fn apply_type_alignments(&self, text: String) -> String {
        let mut aligned = HashMap::new();
        for item in &self.program.items {
            match item {
                Item::Interface(decl) => {
                    if let Some(align) = self.declared_type_alignment(&decl.name) {
                        aligned.insert(llvm_type_name(&decl.name), align);
                    }
                }
                Item::Choice(decl) => {
                    if let Some(align) = self.declared_type_alignment(&decl.name) {
                        aligned.insert(llvm_type_name(&decl.name), align);
                    }
                }
                _ => {}
            }
        }
        if aligned.is_empty() {
            return text;
        }
        let mentions_type = |line: &str, ty: &str| {
            let mut rest = line;
            while let Some(index) = rest.find(ty) {
                let after = &rest[index + ty.len()..];
                let next = after.chars().next();
                if !next.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                    return true;
                }
                rest = after;
            }
            false
        };
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let body = line.trim_end_matches('\n');
            let mut rendered = body.to_string();
            if body.contains(" alloca ") && !body.contains(", align ") {
                for (ty, align) in &aligned {
                    if mentions_type(body, ty) {
                        rendered = format!("{body}, align {align}");
                        break;
                    }
                }
            }
            out.push_str(&rendered);
            if line.ends_with('\n') {
                out.push('\n');
            }
        }
        out
    }
    /// File-scope bindings are emitted as internal globals with the same symbol
    /// shape as the C11 backend. Constant initializers are folded by the shared
    /// const evaluator, so `comptime` values agree across backends.
    pub(crate) fn shape_field(&self, name: &str, field: &str) -> Result<(usize, Ty), String> {
        let fields = self
            .shapes
            .get(name)
            .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
        let index = fields
            .iter()
            .position(|(key, _)| key == field)
            .ok_or_else(|| format!("LLVM backend: shape '{name}' has no field '{field}'"))?;
        Ok((index, self.ast_type(&fields[index].1)?))
    }
    pub(crate) fn zero_value(&self, ty: &Ty) -> Result<String, String> {
        match ty {
            Ty::Bool => Ok("false".to_string()),
            Ty::F32 | Ty::F64 | Ty::FloatLiteral => Ok("0.0".to_string()),
            Ty::Slice(_) => Ok(format!("{{ ptr null, {} 0 }}", self.size_llvm())),
            Ty::Array(_, _) => Ok("zeroinitializer".to_string()),
            Ty::Callback(_) | Ty::CStr | Ty::Opaque(_) | Ty::Ptr(_) | Ty::Task(_) => {
                Ok("null".to_string())
            }
            Ty::Mark(_) => Ok("0".to_string()),
            Ty::Named(name) if self.shapes.contains_key(name) => Ok("zeroinitializer".to_string()),
            Ty::Choice(_) => Ok("zeroinitializer".to_string()),
            _ if ty.is_integer() => Ok("0".to_string()),
            other => Err(format!(
                "LLVM backend cannot make a zero value for '{other}'"
            )),
        }
    }
    /// Byte size of a slice element. Scalars and scalar-only shapes have a
    /// static layout that matches the C11 backend.
    pub(crate) fn element_size(&self, ty: &Ty) -> Result<i64, String> {
        Ok(self.value_layout(ty, &mut Vec::new())?.0)
    }
    /// `(size, alignment)` of a value stored in an LLVM slice. The rules mirror
    /// the C11 struct layout for the scalar subset accepted by
    /// `validate_slice_element`.
    pub(crate) fn value_layout(&self, ty: &Ty, seen: &mut Vec<String>) -> Result<(i64, i64), String> {
        let layout = match ty {
            Ty::Bool | Ty::I8 | Ty::U8 => (1, 1),
            Ty::I16 | Ty::U16 => (2, 2),
            Ty::I32 | Ty::U32 | Ty::IntLiteral | Ty::F32 | Ty::Mark(_) => (4, 4),
            Ty::I64 | Ty::U64 | Ty::F64 | Ty::FloatLiteral => (8, 8),
            Ty::Opaque(_) | Ty::CStr | Ty::Callback(_) | Ty::Ptr(_) | Ty::Task(_) => {
                let pointer = (self.target.size_bits() / 8) as i64;
                (pointer, pointer)
            }
            Ty::Slice(_) => {
                let pointer = (self.target.size_bits() / 8) as i64;
                (pointer * 2, pointer)
            }
            Ty::Array(element, size) => {
                let (element_size, element_alignment) = self.value_layout(element, seen)?;
                (element_size * *size as i64, element_alignment)
            }
            Ty::Named(name) if self.shapes.contains_key(name) => {
                if seen.iter().any(|entry| entry == name) {
                    return Err(format!(
                        "LLVM backend cannot size recursive shape '{name}' for a slice"
                    ));
                }
                seen.push(name.clone());
                let fields = self
                    .shapes
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                let packed = self
                    .shape_decl(name)
                    .and_then(|decl| decl.with_attrs.as_ref())
                    .and_then(|attrs| attrs.bool_attr("packed"))
                    .unwrap_or(false);
                let mut size = 0;
                let mut alignment = 1;
                for (_, field_type) in fields {
                    let field = self.ast_type(&field_type)?;
                    let (field_size, field_alignment) = self.value_layout(&field, seen)?;
                    if packed {
                        size += field_size;
                    } else {
                        size = Self::align_up(size, field_alignment);
                        size += field_size;
                        alignment = alignment.max(field_alignment);
                    }
                }
                if packed {
                    // A packed struct has alignment 1 regardless of its fields.
                    alignment = 1;
                }
                if let Some(align) = self.declared_type_alignment(name) {
                    alignment = alignment.max(align);
                }
                seen.pop();
                (Self::align_up(size, alignment), alignment)
            }
            Ty::Choice(name) => {
                if seen.iter().any(|entry| entry == name) {
                    return Err(format!(
                        "LLVM backend cannot size recursive choice '{name}' for a slice"
                    ));
                }
                seen.push(name.clone());
                let info = self
                    .choices
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve choice '{name}'"))?;
                let mut payload_size = 1i64;
                let mut payload_align = 1i64;
                for variant in &info.variants {
                    let Some(payload) = &variant.ty else {
                        continue;
                    };
                    let ty = self.ast_type(payload)?;
                    let (size, alignment) = self.value_layout(&ty, seen)?;
                    payload_size = payload_size.max(size);
                    payload_align = payload_align.max(alignment);
                }
                seen.pop();
                // The tag is an i32, so a choice is always at least 4-byte
                // aligned. Payloads may declare a larger alignment.
                let alignment = payload_align.max(4);
                let offset = Self::align_up(4, alignment);
                let words = (payload_size + alignment - 1) / alignment;
                (
                    Self::align_up(offset + words * alignment, alignment),
                    alignment,
                )
            }
            other => {
                return Err(format!(
                    "LLVM backend does not support slice element type '{other}'"
                ));
            }
        };
        Ok(layout)
    }
    pub(crate) fn align_up(value: i64, alignment: i64) -> i64 {
        (value + alignment - 1) / alignment * alignment
    }
}
