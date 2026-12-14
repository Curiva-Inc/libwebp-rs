//! Helper macros shared by all modules.

/// Run `$body` with the module stored in `cinfo.$field` temporarily taken out of `cinfo`
/// (C: calling through `cinfo->module->method`; Rust needs the module and `cinfo` borrowed separately).
/// The module is put back whether `$body` succeeds or fails. `$m` is bound to `&mut` the module.
macro_rules! take_mod {
    ($cinfo:expr, $field:ident, |$m:ident| $body:expr) => {{
        let mut $m = $cinfo.$field.take().expect(concat!(
            "module `",
            stringify!($field),
            "` not initialised"
        ));
        let r = $body;
        $cinfo.$field = Some($m);
        r
    }};
}
