use crate::types::Ty;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlvmTarget {
    Native,
    /// A resolved non-host target (wasm32 or a cross-compilation triple).
    Target(crate::attributes::Target),
}

impl LlvmTarget {
    pub fn from_target(target: &crate::attributes::Target) -> Self {
        let host = crate::attributes::Target::host();
        // Treat an explicit host-equivalent triple as Native so IR stays clean,
        // but keep real cross targets (including different env/os/arch) distinct.
        if target.os == host.os
            && target.arch == host.arch
            && target.target_env == host.target_env
            && target.pointer_width == host.pointer_width
        {
            // If the user explicitly asked for wasm32, it's not native.
            if target.is_wasm32() {
                return Self::Target(target.clone());
            }
            return Self::Native;
        }
        if target.is_wasm32() {
            return Self::Target(target.clone());
        }
        // For now native codegen path is used for host; cross targets are
        // represented explicitly.
        Self::Target(target.clone())
    }

    pub fn is_wasm32(&self) -> bool {
        matches!(self, Self::Target(t) if t.is_wasm32())
    }

    pub fn is_windows(&self) -> bool {
        match self {
            Self::Native => cfg!(target_os = "windows"),
            Self::Target(t) => t.os == "windows",
        }
    }

    fn pointer_width(&self) -> u32 {
        match self {
            Self::Native => {
                if cfg!(target_pointer_width = "32") {
                    32
                } else {
                    64
                }
            }
            Self::Target(t) => t.pointer_width,
        }
    }

    pub fn size_llvm_ty(&self) -> &'static str {
        if self.pointer_width() == 32 {
            "i32"
        } else {
            "i64"
        }
    }
    pub fn size_ty(&self) -> Ty {
        if self.pointer_width() == 32 {
            Ty::U32
        } else {
            Ty::U64
        }
    }
    pub fn size_bits(&self) -> u32 {
        self.pointer_width()
    }
    pub fn long_llvm_ty(&self) -> &'static str {
        // C `long` is 32-bit on Windows (LLP64), even on x86_64.
        if self.is_windows() {
            "i32"
        } else if self.pointer_width() == 32 {
            "i32"
        } else {
            "i64"
        }
    }
    pub fn ptr_int_llvm_ty(&self) -> &'static str {
        self.size_llvm_ty()
    }
    pub fn triple(&self) -> Option<String> {
        match self {
            Self::Native => None,
            Self::Target(t) => t.llvm_triple().map(|s| s.to_string()).or_else(|| {
                if t.is_wasm32() {
                    Some("wasm32-unknown-wasi".to_string())
                } else {
                    None
                }
            }),
        }
    }
    pub fn datalayout(&self) -> Option<&'static str> {
        match self {
            Self::Native => None,
            Self::Target(t) => t.llvm_datalayout(),
        }
    }
    pub fn arch(&self) -> crate::abi::Arch {
        match self {
            Self::Native => crate::abi::native_arch().unwrap_or(crate::abi::Arch::X86_64),
            Self::Target(t) => t.abi_arch().unwrap_or(crate::abi::Arch::X86_64),
        }
    }
    pub fn is_native(&self) -> bool {
        matches!(self, Self::Native)
    }

}
