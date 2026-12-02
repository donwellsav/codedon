; codedon-index first-party tag query — Go.
;
; Derived from tree-sitter-go 0.25.0's `queries/tags.scm` (MIT), definitions only. The grammar's
; own query captures ~31k references over 574 files, which is why the index filters to
; `@definition.*` (research §3.4).

(function_declaration name: (identifier) @name) @definition.function
(method_declaration
  receiver: (parameter_list (parameter_declaration type: (_) @container))
  name: (field_identifier) @name) @definition.method

(type_spec name: (type_identifier) @name type: (struct_type)) @definition.struct
(type_spec name: (type_identifier) @name type: (interface_type)) @definition.interface
(type_spec name: (type_identifier) @name) @definition.type

(const_declaration (const_spec name: (identifier) @name)) @definition.constant
(var_declaration (var_spec name: (identifier) @name)) @definition.variable
