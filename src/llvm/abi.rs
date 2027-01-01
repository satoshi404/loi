use super::*;
impl<'a> Emitter<'a> {
    pub(crate) fn declared_return(&self, decl: &FunctionDecl) -> Ty {
        match &decl.return_type {
            Some(ty) => self.ast_type(ty).unwrap_or(Ty::Void),
            None => Ty::Void,
        }
    }
    /// `main` always has a C-compatible `i32` result, even when the Loi flow
    /// omits its return type; the driver then returns zero.
    pub(crate) fn signature_return(&self, decl: &FunctionDecl) -> Ty {
        let declared = self.declared_return(decl);
        if decl.name == "main" && declared == Ty::Void {
            Ty::I32
        } else {
            declared
        }
    }
    /// A variadic parameter is declared with its element type, but its flow
    /// body receives the collected arguments as a `%LoiSlice`, matching C11.
    pub(crate) fn param_ty(&self, param: &Param) -> Result<Ty, String> {
        let ty = self.ast_type(&param.ty)?;
        if param.variadic {
            Ok(Ty::Slice(Box::new(ty)))
        } else {
            Ok(ty)
        }
    }
    pub(crate) fn function_name(&self, decl: &FunctionDecl) -> String {
        if decl.name == "main" {
            return "main".to_string();
        }
        if let Some(exported) = crate::attributes::export_name(&decl.attributes) {
            return exported;
        }
        if decl.external {
            return decl
                .link_name
                .clone()
                .unwrap_or_else(|| sanitize(&decl.name));
        }
        format!("loi_fn_{}", sanitize(&decl.name))
    }
    /// Calling convention family used for by-value records. Untargeted IR is
    /// compiled by the host clang, so the host architecture picks the rules.
    /// wasm32 has no by-value record ABI without multivalue, so generated
    /// bindings keep their shim there.
    pub(crate) fn native_abi_arch(&self) -> Result<crate::abi::Arch, String> {
        if self.target.is_wasm32() {
            return Err(
                "LLVM backend: records passed by value to extern flows need a C shim on wasm32"
                    .to_string(),
            );
        }
        Ok(self.target.arch())
    }
    /// Classify a shape for a by-value extern parameter or return.
    pub(crate) fn record_abi(&self, name: &str) -> Result<crate::abi::AggregateAbi, String> {
        let ty = Ty::Named(name.to_string());
        let (size, align) = self.value_layout(&ty, &mut Vec::new())?;
        let mut fields = Vec::new();
        self.flatten_record_fields(name, 0, &mut fields)?;
        crate::abi::classify(self.native_abi_arch()?, size as u32, align as u32, &fields)
    }
    /// Flatten a scalar-only record into ABI leaf fields at absolute byte
    /// offsets. Packed or over-aligned shapes are rejected: their layout (and
    /// sometimes their ABI class) differs enough that the shim remains safer.
    pub(crate) fn flatten_record_fields(
        &self,
        name: &str,
        base: u32,
        out: &mut Vec<crate::abi::Field>,
    ) -> Result<(), String> {
        if let Some(decl) = self.shape_decl(name)
            && let Some(attrs) = &decl.with_attrs
            && (attrs.bool_attr("packed") == Some(true) || attrs.int_attr("align").is_some())
        {
            return Err(format!(
                "LLVM backend: shape '{name}' with 'packed'/'align' needs a C shim for by-value extern calls"
            ));
        }
        let fields = self
            .shapes
            .get(name)
            .cloned()
            .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
        let mut offset = base;
        for (_, field_type) in fields {
            let ty = self.ast_type(&field_type)?;
            let (size, align) = self.value_layout(&ty, &mut Vec::new())?;
            offset = Self::align_up(offset as i64, align) as u32;
            self.flatten_record_field(&ty, offset, out)?;
            offset += size as u32;
        }
        Ok(())
    }
    pub(crate) fn flatten_record_field(
        &self,
        ty: &Ty,
        offset: u32,
        out: &mut Vec<crate::abi::Field>,
    ) -> Result<(), String> {
        use crate::abi::{Field, FieldClass};
        match ty {
            Ty::Named(name) if self.shapes.contains_key(name) => {
                return self.flatten_record_fields(name, offset, out);
            }
            Ty::Choice(name) => {
                return Err(format!(
                    "LLVM backend: union '{name}' passed by value needs a C shim"
                ));
            }
            Ty::Slice(_) => {
                return Err(
                    "LLVM backend: slice fields in a by-value record need a C shim".to_string(),
                );
            }
            _ => {}
        }
        let (size, _) = self.value_layout(ty, &mut Vec::new())?;
        if size == 0 {
            return Ok(());
        }
        let class = match ty {
            Ty::F32 | Ty::F64 | Ty::FloatLiteral => FieldClass::Float,
            _ => FieldClass::Integer,
        };
        out.push(Field {
            offset,
            size: size as u32,
            class,
        });
        Ok(())
    }
    /// C ABI classification of the `%LoiSlice` record (`{ ptr, size }`).
    /// On Microsoft x64 it crosses the boundary by reference; on System V it
    /// splits into two integer registers.
    pub(crate) fn slice_abi(&self) -> Result<crate::abi::AggregateAbi, String> {
        use crate::abi::{Field, FieldClass};
        let pointer = (self.target.size_bits() / 8) as u32;
        let fields = vec![
            Field {
                offset: 0,
                size: pointer,
                class: FieldClass::Integer,
            },
            Field {
                offset: pointer,
                size: pointer,
                class: FieldClass::Integer,
            },
        ];
        crate::abi::classify(
            self.native_abi_arch()?,
            pointer * 2,
            pointer,
            &fields,
        )
    }
    pub(crate) fn extern_value_abi(&self, ty: &Ty) -> Result<ExternValueAbi, String> {
        match ty {
            Ty::Array(..) => {
                // C array parameters decay to pointers in the extern ABI.
                Ok(ExternValueAbi::Plain("ptr".to_string()))
            }
            Ty::Slice(_) => Ok(ExternValueAbi::Aggregate {
                llvm: "%LoiSlice".to_string(),
                abi: self.slice_abi()?,
            }),
            Ty::Named(name) if self.shapes.contains_key(name) => Ok(ExternValueAbi::Aggregate {
                llvm: self.llvm_type(ty)?,
                abi: self.record_abi(name)?,
            }),
            Ty::Choice(_) => Err(
                "LLVM backend: unions/choices passed by value to extern flows need a C shim"
                    .to_string(),
            ),
            _ => Ok(ExternValueAbi::Plain(self.llvm_type(ty)?)),
        }
    }
    pub(crate) fn extern_abi(&self, decl: &FunctionDecl) -> Result<ExternAbi, String> {
        let ret = self.extern_value_abi(&self.signature_return(decl))?;
        let mut params = Vec::with_capacity(decl.params.len());
        for param in &decl.params {
            if param.direction != Direction::In {
                params.push(ExternValueAbi::Plain("ptr".to_string()));
            } else if param.variadic {
                params.push(ExternValueAbi::Plain("%LoiSlice".to_string()));
            } else if let Some("data") = param.c_pass.as_deref() {
                // `c_pass: "data"`: pass the slice buffer pointer (ptr) instead
                // of the full %LoiSlice struct.
                params.push(ExternValueAbi::Plain("ptr".to_string()));
            } else {
                let ty = self.ast_type(&param.ty)?;
                params.push(self.extern_value_abi(&ty)?);
            }
        }
        Ok(ExternAbi { ret, params })
    }
    /// Render an extern declaration with the coerced C ABI types.
    pub(crate) fn extern_declaration_text(&self, decl: &FunctionDecl) -> Result<String, String> {
        let abi = self.extern_abi(decl)?;
        let name = self.function_name(decl);
        let mut operands: Vec<String> = Vec::new();
        let return_ty = match &abi.ret {
            ExternValueAbi::Plain(ty) => ty.clone(),
            ExternValueAbi::Aggregate { llvm, abi } => match &abi.ret {
                crate::abi::Ret::Struct => llvm.clone(),
                crate::abi::Ret::Piece(piece) => piece.call.clone(),
                crate::abi::Ret::Pair { first, second } => {
                    format!("{{ {}, {} }}", first.call, second.call)
                }
                crate::abi::Ret::Int16 { .. } => "[2 x i64]".to_string(),
                crate::abi::Ret::Indirect => {
                    operands.push(format!("ptr sret({llvm}) align {}", abi.align));
                    "void".to_string()
                }
            },
        };
        for value in &abi.params {
            match value {
                ExternValueAbi::Plain(ty) => operands.push(ty.clone()),
                ExternValueAbi::Aggregate { llvm, abi } => match &abi.param {
                    crate::abi::Param::Direct(pieces) => {
                        operands.extend(pieces.iter().map(|piece| piece.call.clone()));
                    }
                    crate::abi::Param::Int8 { .. } => operands.push("i64".to_string()),
                    crate::abi::Param::Int16 { .. } => operands.push("[2 x i64]".to_string()),
                    crate::abi::Param::Hfa {
                        element_size,
                        count,
                    } => {
                        let element = if *element_size == 4 {
                            "float"
                        } else {
                            "double"
                        };
                        operands.push(format!("[{count} x {element}] alignstack(8)"));
                    }
                    crate::abi::Param::Indirect { byval: true } => {
                        operands.push(format!("ptr byval({llvm}) align {}", abi.align));
                    }
                    crate::abi::Param::Indirect { byval: false } => {
                        operands.push("ptr".to_string());
                    }
                },
            }
        }
        Ok(format!(
            "declare {return_ty} @{name}({})\n",
            operands.join(", ")
        ))
    }
    pub(crate) fn callback_thunk_name(decl: &FunctionDecl) -> String {
        format!("loi_cb_{}", sanitize(&decl.name))
    }

    /// Whether a flow needs a C-ABI wrapper when used as `callback(flow)` on
    /// Windows. Microsoft x64 passes and returns the 16-byte `%LoiSlice` record
    /// by reference, while internal Loi flows use the LLVM struct by value.
    pub(crate) fn flow_needs_slice_callback_thunk(
        &self,
        decl: &FunctionDecl,
    ) -> Result<bool, String> {
        if !self.target.is_windows()
            || decl.external
            || decl.async_
            || decl
                .params
                .iter()
                .any(|param| param.direction != Direction::In || param.variadic)
        {
            return Ok(false);
        }
        for param in &decl.params {
            if matches!(self.ast_type(&param.ty)?, Ty::Slice(_)) {
                return Ok(true);
            }
        }
        Ok(matches!(self.declared_return(decl), Ty::Slice(_)))
    }

    /// Emit C-ABI thunks for flows used as callbacks with slice parameters or
    /// slice results on Windows.
    pub(crate) fn emit_slice_callback_thunks(&self) -> Result<String, String> {
        let mut out = String::new();
        if !self.target.is_windows() {
            return Ok(out);
        }
        let declarations = self
            .program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Function(decl) => Some(decl.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        for decl in declarations {
            if !self.flow_needs_slice_callback_thunk(&decl)? {
                continue;
            }
            let name = Self::callback_thunk_name(&decl);
            let ret = self.declared_return(&decl);
            let sret = matches!(&ret, Ty::Slice(_));
            let align = self.slice_abi()?.align;
            let mut params = Vec::new();
            let mut call_args = Vec::new();
            let mut prelude = String::new();
            if sret {
                params.push(format!("ptr sret(%LoiSlice) align {align} %ret"));
            }
            for (index, param) in decl.params.iter().enumerate() {
                let ty = self.ast_type(&param.ty)?;
                let arg = format!("%arg{index}");
                if matches!(ty, Ty::Slice(_)) {
                    params.push(format!("ptr {arg}"));
                    let value = format!("%arg{index}.value");
                    prelude.push_str(&format!(
                        "  {value} = load %LoiSlice, ptr {arg}, align {align}\n"
                    ));
                    call_args.push(format!("%LoiSlice {value}"));
                } else {
                    let llvm = self.llvm_type(&ty)?;
                    params.push(format!("{llvm} {arg}"));
                    call_args.push(format!("{llvm} {arg}"));
                }
            }
            let callee = self.function_name(&decl);
            let call = format!("@{callee}({})", call_args.join(", "));
            let (llvm_ret, body) = if sret {
                (
                    "void".to_string(),
                    format!(
                        "  %thunk.call = call %LoiSlice {call}\n  store %LoiSlice %thunk.call, ptr %ret, align {align}\n  ret void\n"
                    ),
                )
            } else if ret == Ty::Void || ret == Ty::Never {
                (
                    "void".to_string(),
                    format!("  call void {call}\n  ret void\n"),
                )
            } else {
                let llvm_ret = self.llvm_type(&ret)?;
                (
                    llvm_ret.clone(),
                    format!(
                        "  %thunk.call = call {llvm_ret} {call}\n  ret {llvm_ret} %thunk.call\n"
                    ),
                )
            };
            out.push_str(&format!(
                "define internal {llvm_ret} @{name}({}) nounwind {{\nentry:\n{prelude}{body}}}\n\n",
                params.join(", ")
            ));
        }
        Ok(out)
    }

    pub(crate) fn spill_record(&mut self, llvm: &str, value: &str) -> String {
        let slot = self.fresh("%abi.arg");
        self.current.line(format!("{slot} = alloca {llvm}"));
        self.current
            .line(format!("store {llvm} {value}, ptr {slot}"));
        slot
    }
    pub(crate) fn byte_pointer(&mut self, address: &str, offset: u32) -> String {
        if offset == 0 {
            return address.to_string();
        }
        let pointer = self.fresh("%abi.ptr");
        self.current.line(format!(
            "{pointer} = getelementptr i8, ptr {address}, i64 {offset}"
        ));
        pointer
    }
    pub(crate) fn lower_aggregate_param(
        &mut self,
        llvm: &str,
        abi: &crate::abi::AggregateAbi,
        address: &str,
    ) -> Result<Vec<String>, String> {
        let mut operands = Vec::new();
        match &abi.param {
            crate::abi::Param::Direct(pieces) => {
                for piece in pieces {
                    let pointer = self.byte_pointer(address, piece.offset);
                    let value = self.fresh("%abi.piece");
                    self.current.line(format!(
                        "{value} = load {}, ptr {pointer}",
                        piece.load.llvm()
                    ));
                    operands.push(format!("{} {value}", piece.call));
                }
            }
            crate::abi::Param::Int8 { size } => {
                let width = size * 8;
                let value = self.fresh("%abi.int");
                self.current
                    .line(format!("{value} = load i{width}, ptr {address}"));
                if width == 64 {
                    operands.push(format!("i64 {value}"));
                } else {
                    let extended = self.fresh("%abi.ext");
                    self.current
                        .line(format!("{extended} = zext i{width} {value} to i64"));
                    operands.push(format!("i64 {extended}"));
                }
            }
            crate::abi::Param::Int16 { size } => {
                let array = self.fresh("%abi.arr");
                self.current.line(format!("{array} = alloca [2 x i64]"));
                self.current
                    .line(format!("store [2 x i64] zeroinitializer, ptr {array}"));
                self.current.line(format!(
                    "call void @llvm.memcpy.p0.p0.{sz}(ptr {array}, ptr {address}, {sz} {size}, i1 false)",
                    sz = self.size_llvm()
                ));
                let value = self.fresh("%abi.pair");
                self.current
                    .line(format!("{value} = load [2 x i64], ptr {array}"));
                operands.push(format!("[2 x i64] {value}"));
            }
            crate::abi::Param::Hfa {
                element_size,
                count,
            } => {
                let element = if *element_size == 4 {
                    "float"
                } else {
                    "double"
                };
                let array = format!("[{count} x {element}]");
                let value = self.fresh("%abi.hfa");
                self.current
                    .line(format!("{value} = load {array}, ptr {address}"));
                operands.push(format!("{array} alignstack(8) {value}"));
            }
            crate::abi::Param::Indirect { byval } => {
                if *byval {
                    operands.push(format!("ptr byval({llvm}) align {} {address}", abi.align));
                } else {
                    operands.push(format!("ptr {address}"));
                }
            }
        }
        Ok(operands)
    }
    pub(crate) fn store_aggregate_return(
        &mut self,
        llvm: &str,
        abi: &crate::abi::AggregateAbi,
        slot: &str,
        returned: &str,
    ) -> Result<(), String> {
        match &abi.ret {
            crate::abi::Ret::Struct => {
                self.current
                    .line(format!("store {llvm} {returned}, ptr {slot}"));
            }
            crate::abi::Ret::Piece(piece) => {
                let pointer = self.byte_pointer(slot, piece.offset);
                self.current
                    .line(format!("store {} {returned}, ptr {pointer}", piece.call));
            }
            crate::abi::Ret::Pair { first, second } => {
                let literal = format!("{{ {}, {} }}", first.call, second.call);
                let first_value = self.fresh("%abi.first");
                self.current.line(format!(
                    "{first_value} = extractvalue {literal} {returned}, 0"
                ));
                let first_pointer = self.byte_pointer(slot, first.offset);
                self.current.line(format!(
                    "store {} {first_value}, ptr {first_pointer}",
                    first.call
                ));
                let second_value = self.fresh("%abi.second");
                self.current.line(format!(
                    "{second_value} = extractvalue {literal} {returned}, 1"
                ));
                let second_pointer = self.byte_pointer(slot, second.offset);
                self.current.line(format!(
                    "store {} {second_value}, ptr {second_pointer}",
                    second.call
                ));
            }
            crate::abi::Ret::Int16 { size } => {
                let temporary = self.fresh("%abi.ret16");
                self.current.line(format!("{temporary} = alloca [2 x i64]"));
                self.current
                    .line(format!("store [2 x i64] {returned}, ptr {temporary}"));
                self.current.line(format!(
                    "call void @llvm.memcpy.p0.p0.{sz}(ptr {slot}, ptr {temporary}, {sz} {size}, i1 false)",
                    sz = self.size_llvm()
                ));
            }
            crate::abi::Ret::Indirect => {
                return Err("LLVM backend: indirect sret return reached a direct path".to_string());
            }
        }
        Ok(())
    }
}
