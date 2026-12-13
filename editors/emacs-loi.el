;;; emacs-loi.el --- Loi Flow Syntax and LSP support -*- lexical-binding: t; -*-
;;
;; Usage:
;;   (setq loi-lsp-command '("/absolute/path/to/loi-lsp"))
;;   (load "/absolute/path/to/loi/editors/emacs-loi.el")
;;
;; `cargo build` produces the separate `loi-lsp` executable next to `loi`.
;; Eglot is built into Emacs 29+; `M-x eglot` starts the session in a .loi buffer.
;; If you use lsp-mode instead, require it before loading this file.

(defgroup loi nil
  "Loi language support."
  :group 'languages)

(defcustom loi-lsp-command '("loi-lsp")
  "Command used to start the Loi language server.
Use an absolute path, or add the binary to `exec-path'."
  :type '(repeat string)
  :group 'loi)

(defconst loi-keywords
  '("alloc" "and" "as" "break" "choice" "clone" "comptime" "continue"
    "else" "extern" "false" "flow" "for" "give" "guard" "if" "import"
    "in" "io" "is" "mark" "mut" "not" "opaque" "open" "or" "protect"
    "pure" "quote" "region" "sealed" "shape" "splice" "true" "unquote"
    "unsafe" "while" "with")
  "Loi keywords, including effect and comptime modifiers.")

(defconst loi-types
  '("i8" "i16" "i32" "i64" "u8" "u16" "u32" "u64" "f32" "f64"
    "bool" "cstr" "callback" "void" "Code")
  "Loi primitive and builtin type names.")

(defconst loi-font-lock-keywords
  `((,(regexp-opt loi-keywords 'symbols) . font-lock-keyword-face)
    (,(regexp-opt loi-types 'symbols) . font-lock-type-face)
    ("//.*$" . font-lock-comment-face)
    ("\"\\(?:\\\\.\\|[^\"\\\\]\\)*\"" . font-lock-string-face)
    ("\\_<0[xX][0-9a-fA-F_]+\\_>\\|\\_<[0-9][0-9_]*\\(?:\\.[0-9_]+\\)?\\_>"
     . font-lock-constant-face)
    ("<->\\|<-\\|->\\|=>" . font-lock-builtin-face)
    ("\\_<flow\\s-+\\([A-Za-z_][A-Za-z0-9_]*\\)" 1 font-lock-function-name-face)
    ("\\_<\\(?:shape\\|mark\\|choice\\|opaque\\)\\s-+\\([A-Za-z_][A-Za-z0-9_]*\\)"
     1 font-lock-type-face))
  "Font-lock rules for `loi-mode'.")

(define-derived-mode loi-mode prog-mode "Loi"
  "Major mode for Loi Flow Syntax."
  (setq-local comment-start "// ")
  (setq-local comment-end "")
  (setq-local font-lock-defaults '(loi-font-lock-keywords)))

(add-to-list 'auto-mode-alist '("\\.loi\\'" . loi-mode))

(defun loi--eglot-contact (_interactive)
  "Return the eglot contact for the Loi language server."
  loi-lsp-command)

(with-eval-after-load 'eglot
  (add-to-list 'eglot-server-programs '(loi-mode . loi--eglot-contact)))

(with-eval-after-load 'lsp-mode
  (lsp-register-client
   (make-lsp-client
    :new-connection (lsp-stdio-connection (lambda () loi-lsp-command))
    :major-modes '(loi-mode)
    :server-id 'loi-lsp)))

(provide 'emacs-loi)
;;; emacs-loi.el ends here
