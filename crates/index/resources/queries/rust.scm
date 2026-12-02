; codedon-index first-party tag query — Rust.
;
; Derived from tree-sitter-rust 0.24.2's `queries/tags.scm` (MIT), corrected for the index:
; only `@definition.*` captures are used (references are deliberately absent: the index stores
; definitions, research §3.4), and methods carry their impl/trait container so the UI can render
; `Type::method`. Grammar bumps are recorded upgrades with a symbol-golden diff.

(function_item name: (identifier) @name) @definition.function
(function_signature_item name: (identifier) @name) @definition.function
(struct_item name: (type_identifier) @name) @definition.struct
(union_item name: (type_identifier) @name) @definition.struct
(enum_item name: (type_identifier) @name) @definition.enum
(trait_item name: (type_identifier) @name) @definition.trait
(type_item name: (type_identifier) @name) @definition.type
(mod_item name: (identifier) @name) @definition.module
(macro_definition name: (identifier) @name) @definition.macro
(const_item name: (identifier) @name) @definition.constant
(static_item name: (identifier) @name) @definition.variable

; Methods with their container: `impl Foo { fn bar() }` → bar (container Foo).
(impl_item
  type: (_) @container
  body: (declaration_list
    (function_item name: (identifier) @name) @definition.method))

; Trait methods: `trait T { fn m(); }` is a signature, not a body item.
(trait_item
  name: (type_identifier) @container
  body: (declaration_list
    (function_signature_item name: (identifier) @name) @definition.method))

; Trait default methods: `trait T { fn m() {} }` → m (container T).
(trait_item
  name: (type_identifier) @container
  body: (declaration_list
    (function_item name: (identifier) @name) @definition.method))
