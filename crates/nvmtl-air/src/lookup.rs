//! Container half of `nvExtractLinkedAir`
//! (`NVMTLCompiler.m:1230-1257`).
//!
//! MPS metallibs expose `[[visible]]` functions such as `prefixPrimary_f` as
//! inner functions of a stitching module, not as `MTLFunction`s. The compiler
//! finds the module that defines the name and hands its whole AIR module to
//! `nakc` as `link=NAME@PATH`.
//!
//! The C function does three things:
//!
//! 1. a `memmem` fast reject when the requested name does not occur anywhere
//!    in the container bytes;
//! 2. `mtllib_parse` over the container;
//! 3. for each module, `air_read` and a `strcmp` over the module's inner
//!    function names.
//!
//! Steps 1 and 3's *container* side are here. The inner-function scan needs
//! the LLVM bitstream/IR reader (`bitstream.c`, `airir.c`), which is a
//! separate port; the caller supplies that predicate and receives the module
//! bytes, so the lookup order and fast reject stay identical to C.

use crate::metallib::Metallib;

/// Port of `memmem` as used by the fast reject. An empty needle is never
/// passed by the caller and yields `false`.
fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Selects the first module in `container` for which `defines` is true,
/// reproducing `nvExtractLinkedAir`'s container handling.
///
/// * An empty name, a name that does not occur in the container, or a
///   container that fails to parse returns `None` (C returns `nil` without
///   reporting the parse error).
/// * `defines` is called with each entry's module bytes in declaration order;
///   it must implement the `air_read` + name comparison over the module.
///
/// The returned slice is the module's bitcode, exactly what the C function
/// writes to `link-<pid>-<name>.air`.
pub fn find_linked_module<'a, F>(
    container: &'a [u8],
    name: &str,
    mut defines: F,
) -> Option<&'a [u8]>
where
    F: FnMut(&'a [u8]) -> bool,
{
    if name.is_empty() || !contains_bytes(container, name.as_bytes()) {
        return None;
    }
    let metallib = Metallib::parse(container).ok()?;
    for function in metallib.functions() {
        if defines(function.module()) {
            return Some(function.module());
        }
    }
    None
}
