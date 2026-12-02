; codedon-index first-party tag query — C.
;
; Derived from tree-sitter-c 0.24.2's `queries/tags.scm` (MIT), definitions only, plus the
; function/macro/variable forms a C codebase actually defines.

(struct_specifier name: (type_identifier) @name body: (field_declaration_list)) @definition.struct
(union_specifier name: (type_identifier) @name) @definition.struct
(enum_specifier name: (type_identifier) @name) @definition.enum

(function_definition declarator: (function_declarator declarator: (identifier) @name)) @definition.function
(function_declarator declarator: (identifier) @name) @definition.function
(function_declarator declarator: (pointer_declarator declarator: (identifier) @name)) @definition.function

(type_definition declarator: (type_identifier) @name) @definition.type
(preproc_function_def name: (identifier) @name) @definition.macro
(preproc_def name: (identifier) @name) @definition.macro
