//! # cBach macros
//!
//! Provides the [`bach!`] procedural macro: a compile-time DSL for building a
//! `cbach_core::Agent` from cBach surface syntax. It is re-exported from
//! `cbach-rs`, so users depend only on that crate.
//!
//! ## Example
//!
//! ```ignore
//! use cbach_rs::bach;
//! // tell(person(Namur, 20)) ; ask(person(?n, var t))
//! let t = "20";
//! let agent = bach!(tell(person(Namur, 20)) ; ask(person(?n, var t)));
//! ```

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::quote;
use syn::{
    parenthesized,
    parse::{Parse, ParseStream},
    parse_macro_input, Expr, Ident, LitInt, LitStr, Token,
};

// A parsed cBach term — a primitive's argument (a bare atom or a compound).
enum BachTerm {
    Atom(String),                                      // bareword / number / "string"
    Value(Expr),                                       // var <expr>  (Rust splice)
    Compound { functor: String, args: Vec<BachLeaf> }, // f(field, …)
}

// A field inside a compound term. Flat: a field is never another compound.
enum BachLeaf {
    Atom(String), // bareword / number / "string"
    Var(String),  // ?x
    Value(Expr),  // var <expr>  (Rust splice)
}

// A parsed cBach expression. Operator precedence, loosest to tightest, is
// choice (`+`) < parallel (`||`) < sequence (`;`), and each operator is
// right-associative — matching `cbach-language`'s parser.
enum BachExpr {
    Primitive { prim: String, term: BachTerm },
    Seq(Box<BachExpr>, Box<BachExpr>),
    Par(Box<BachExpr>, Box<BachExpr>),
    Choice(Box<BachExpr>, Box<BachExpr>),
}

impl Parse for BachExpr {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        parse_choice(input)
    }
}

// choice := para ('+' choice)?
fn parse_choice(input: ParseStream) -> syn::Result<BachExpr> {
    let left = parse_para(input)?;
    if input.peek(Token![+]) {
        input.parse::<Token![+]>()?;
        let right = parse_choice(input)?;
        Ok(BachExpr::Choice(Box::new(left), Box::new(right)))
    } else {
        Ok(left)
    }
}

// para := seq ('||' para)?
fn parse_para(input: ParseStream) -> syn::Result<BachExpr> {
    let left = parse_seq(input)?;
    if input.peek(Token![||]) {
        input.parse::<Token![||]>()?;
        let right = parse_para(input)?;
        Ok(BachExpr::Par(Box::new(left), Box::new(right)))
    } else {
        Ok(left)
    }
}

// seq := primary (';' seq)?
fn parse_seq(input: ParseStream) -> syn::Result<BachExpr> {
    let left = parse_primary(input)?;
    if input.peek(Token![;]) {
        input.parse::<Token![;]>()?;
        let right = parse_seq(input)?;
        Ok(BachExpr::Seq(Box::new(left), Box::new(right)))
    } else {
        Ok(left)
    }
}

// primary := '(' choice ')' | PRIM '(' term ')'
fn parse_primary(input: ParseStream) -> syn::Result<BachExpr> {
    // Parenthesised sub-expression.
    if input.peek(syn::token::Paren) {
        let content;
        parenthesized!(content in input);
        return content.parse::<BachExpr>();
    }

    // Primitive: one of tell / ask / nask / get, then `(term)`.
    let prim: Ident = input.parse()?;
    let prim = prim.to_string();
    match prim.as_str() {
        "tell" | "ask" | "nask" | "get" => {}
        _ => {
            return Err(syn::Error::new(
                Span::call_site(),
                "expected one of the primitives: tell, ask, nask, get",
            ))
        }
    }

    let content;
    parenthesized!(content in input);
    let term = parse_term(&content)?;
    if !content.is_empty() {
        return Err(content.error("expected a single term"));
    }
    Ok(BachExpr::Primitive { prim, term })
}

// term := NUMBER | STRING | "var" <expr> | functor '(' fields ')' | atom
// A bare `?variable` is not a term (only a field may be a variable).
fn parse_term(input: ParseStream) -> syn::Result<BachTerm> {
    if input.peek(Token![?]) {
        return Err(input.error("a bare `?variable` is not a term; use it as a field, e.g. f(?x)"));
    }
    if input.peek(LitInt) {
        let lit: LitInt = input.parse()?;
        return Ok(BachTerm::Atom(lit.base10_digits().to_string()));
    }
    if input.peek(LitStr) {
        let lit: LitStr = input.parse()?;
        return Ok(BachTerm::Atom(lit.value()));
    }

    let ident: Ident = input.parse()?;
    // `var <expr>` splices a Rust value (`var` is reserved in the macro).
    if ident == "var" {
        let expr: Expr = input.parse()?;
        return Ok(BachTerm::Value(expr));
    }
    // A functor is an identifier immediately followed by `(fields)`.
    if input.peek(syn::token::Paren) {
        let content;
        parenthesized!(content in input);
        let args = parse_leaf_args(&content)?;
        return Ok(BachTerm::Compound { functor: ident.to_string(), args });
    }
    // Otherwise a bareword atom.
    Ok(BachTerm::Atom(ident.to_string()))
}

// field := '?' name | NUMBER | STRING | "var" <expr> | atom   (never a compound)
fn parse_leaf(input: ParseStream) -> syn::Result<BachLeaf> {
    if input.peek(Token![?]) {
        input.parse::<Token![?]>()?;
        let name: Ident = input.parse()?;
        return Ok(BachLeaf::Var(name.to_string()));
    }
    if input.peek(LitInt) {
        let lit: LitInt = input.parse()?;
        return Ok(BachLeaf::Atom(lit.base10_digits().to_string()));
    }
    if input.peek(LitStr) {
        let lit: LitStr = input.parse()?;
        return Ok(BachLeaf::Atom(lit.value()));
    }

    let ident: Ident = input.parse()?;
    if ident == "var" {
        let expr: Expr = input.parse()?;
        return Ok(BachLeaf::Value(expr));
    }
    // A field followed by `(` would be a nested term — rejected (terms are flat).
    if input.peek(syn::token::Paren) {
        return Err(input.error("nested terms are not allowed; a field must be an atom or ?variable"));
    }
    Ok(BachLeaf::Atom(ident.to_string()))
}

// Comma-separated fields, at least one.
fn parse_leaf_args(input: ParseStream) -> syn::Result<Vec<BachLeaf>> {
    let mut args = vec![parse_leaf(input)?];
    while input.peek(Token![,]) {
        input.parse::<Token![,]>()?;
        args.push(parse_leaf(input)?);
    }
    Ok(args)
}

// Expand a term into a `cbach_rs::builder` constructor call.
fn expand_term(term: &BachTerm) -> TokenStream2 {
    match term {
        BachTerm::Atom(name) => quote! { ::cbach_rs::builder::atom(#name) },
        // A top-level splice is an arity-0 atom whose name is the Rust value.
        BachTerm::Value(expr) => quote! { ::cbach_rs::builder::atom(#expr) },
        BachTerm::Compound { functor, args } => {
            let fields = args.iter().map(expand_leaf);
            quote! { ::cbach_rs::builder::compound(#functor, vec![#(#fields),*]) }
        }
    }
}

// Expand a field into a `cbach_rs::builder` leaf constructor call.
fn expand_leaf(leaf: &BachLeaf) -> TokenStream2 {
    match leaf {
        BachLeaf::Atom(name) => quote! { ::cbach_rs::builder::field(#name) },
        BachLeaf::Var(name) => quote! { ::cbach_rs::builder::var(#name) },
        BachLeaf::Value(expr) => quote! { ::cbach_rs::builder::field(#expr) },
    }
}

// Expand an expression into `cbach_rs::builder` calls.
fn expand(expr: &BachExpr) -> TokenStream2 {
    match expr {
        BachExpr::Primitive { prim, term } => {
            let func = Ident::new(prim, Span::call_site());
            let term = expand_term(term);
            quote! { ::cbach_rs::builder::#func(#term) }
        }
        BachExpr::Seq(left, right) => {
            let (l, r) = (expand(left), expand(right));
            quote! { ::cbach_rs::builder::seq(#l, #r) }
        }
        BachExpr::Par(left, right) => {
            let (l, r) = (expand(left), expand(right));
            quote! { ::cbach_rs::builder::par(#l, #r) }
        }
        BachExpr::Choice(left, right) => {
            let (l, r) = (expand(left), expand(right));
            quote! { ::cbach_rs::builder::choice(#l, #r) }
        }
    }
}

/// Build a `cbach_core::Agent` from cBach surface syntax at compile time.
///
/// Operators follow cBach precedence — `+` (choice) < `||` (parallel) < `;`
/// (sequence) — and are right-associative. Each `tell`/`ask`/`nask`/`get`
/// primitive takes a **term**: a bare atom (a bareword, number, or `"string"`)
/// or a compound `f(field, …)`. A **field** is an atom, a `?x` variable, or a
/// `var <expr>` Rust splice. Terms are flat, so a field is never another compound.
///
/// # Example
///
/// ```ignore
/// let agent = bach!(tell(person(Namur, 30)) ; ask(person(?n, 30)));
/// ```
#[proc_macro]
pub fn bach(input: TokenStream) -> TokenStream {
    let expr = parse_macro_input!(input as BachExpr);
    expand(&expr).into()
}
