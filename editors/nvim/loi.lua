-- Loi Flow Syntax and LSP support for Neovim.
--
-- Usage (from init.lua):
--   vim.g.loi_lsp_cmd = "/absolute/path/to/loi-lsp"  -- string or list
--   vim.opt.runtimepath:append("/absolute/path/to/loi/editors/nvim")
--   dofile("/absolute/path/to/loi/editors/nvim/loi.lua")
--
-- `cargo build` produces the separate `loi-lsp` executable next to `loi`.
-- Neovim 0.11+ uses the built-in vim.lsp.config API; older releases fall back
-- to nvim-lspconfig when it is installed.
--
-- Optional settings:
--   vim.g.loi_lsp_cmd = { "/path/to/loi-lsp" }
--   vim.g.loi_lsp_root_markers = { "build.loi", ".git" }
--   vim.g.loi_lsp_keymaps = false          -- disable the buffer-local maps
--   vim.g.loi_lsp_autocomplete = true      -- Neovim 0.11+ only

vim.filetype.add({ extension = { loi = "loi" } })

vim.api.nvim_create_autocmd("FileType", {
  pattern = "loi",
  callback = function()
    vim.bo.commentstring = "// %s"
  end,
})

local configured = vim.g.loi_lsp_cmd or "loi-lsp"
local cmd = type(configured) == "table" and configured or { configured }
local root_markers = vim.g.loi_lsp_root_markers or { "build.loi", "loi.zon", ".git" }

local function on_attach(client, bufnr)
  if vim.g.loi_lsp_keymaps ~= false then
    local map = function(mode, lhs, rhs, desc)
      vim.keymap.set(mode, lhs, rhs, { buffer = bufnr, desc = "Loi: " .. desc })
    end
    map("n", "K", vim.lsp.buf.hover, "hover")
    map("n", "gd", vim.lsp.buf.definition, "go to definition")
    map("n", "gr", vim.lsp.buf.references, "references")
    map("n", "gri", vim.lsp.buf.implementation, "implementations")
    map("n", "<C-k>", vim.lsp.buf.signature_help, "signature help")
    map("n", "<leader>rn", vim.lsp.buf.rename, "rename")
    map("n", "<leader>ca", vim.lsp.buf.code_action, "code action")
  end
  if vim.g.loi_lsp_autocomplete and vim.lsp.completion then
    vim.lsp.completion.enable(true, client.id, bufnr, { autotrigger = true })
  end
end

if vim.lsp.config then
  vim.lsp.config("loi_lsp", {
    cmd = cmd,
    filetypes = { "loi" },
    root_markers = root_markers,
    on_attach = on_attach,
  })
  vim.lsp.enable("loi_lsp")
else
  local ok, configs = pcall(require, "lspconfig.configs")
  if ok then
    local util = require("lspconfig.util")
    configs.loi_lsp = {
      default_config = {
        cmd = cmd,
        filetypes = { "loi" },
        root_dir = util.root_pattern(unpack(root_markers)),
        single_file_support = true,
        on_attach = on_attach,
      },
    }
    require("lspconfig").loi_lsp.setup({})
  else
    vim.notify(
      "loi: Neovim 0.11+ or nvim-lspconfig is required for LSP support",
      vim.log.levels.WARN
    )
  end
end
