" Vim/Neovim syntax file for Loi.
" Add `editors/nvim` to 'runtimepath' (or copy this file into
" ~/.config/nvim/syntax/) together with the filetype entry in loi.lua.
if exists("b:current_syntax")
  finish
endif

syntax keyword loiKeyword
      \ alloc and as break choice clone comptime continue else extern false flow
      \ for give guard if import in io is mark mut not opaque open or protect pure
      \ quote region sealed shape splice true unquote unsafe while with

syntax keyword loiType
      \ i8 i16 i32 i64 u8 u16 u32 u64 f32 f64 bool cstr callback void Code

syntax match loiDirection /<->\|<-\|->\|=>/
syntax match loiNumber /\v<0[xX][0-9a-fA-F_]+>|<0[bB][01_]+>|<[0-9][0-9_]*(\.[0-9_]+)?([eE][+-]?[0-9_]+)?>/
syntax match loiComment "//.*$"
syntax region loiString start=/"/ skip=/\\"/ end=/"/
syntax match loiFunction /\v(flow\s+)@<=[A-Za-z_]\w*/
syntax match loiTypeName /\v((shape|mark|choice|opaque)\s+)@<=[A-Za-z_]\w*/

highlight default link loiKeyword Keyword
highlight default link loiType Type
highlight default link loiTypeName Type
highlight default link loiDirection Operator
highlight default link loiNumber Number
highlight default link loiComment Comment
highlight default link loiString String
highlight default link loiFunction Function

let b:current_syntax = "loi"
