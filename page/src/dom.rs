//! Elements: `el("div").class("card").kids(("Hello ", el("b").kid("you")))`.

use std::ops::Deref;

use js_sys::Function;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Event, HtmlElement, Node, Window};

pub fn window() -> Window {
    web_sys::window().expect("a window")
}

pub fn document() -> Document {
    window().document().expect("a document")
}

/// A function for the browser to call. It's freed when the browser has no
/// more use for it.
pub fn callback<E: wasm_bindgen::convert::FromWasmAbi + 'static>(f: impl FnMut(E) + 'static) -> Function
where
    dyn FnMut(E): wasm_bindgen::closure::WasmClosure,
{
    Closure::<dyn FnMut(E)>::new(f).into_js_value().unchecked_into()
}

pub fn later(ms: i32, f: impl FnOnce() + 'static) {
    let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(Closure::once_into_js(f).unchecked_ref(), ms);
}

pub fn on_window(event: &str, f: impl FnMut(Event) + 'static) {
    let _ = window().add_event_listener_with_callback(event, &callback(f));
}

#[derive(Clone, PartialEq)]
pub struct El(pub HtmlElement);

impl Deref for El {
    type Target = HtmlElement;
    fn deref(&self) -> &HtmlElement {
        &self.0
    }
}

pub fn el(tag: &str) -> El {
    El(document().create_element(tag).expect("a tag's name").unchecked_into())
}

impl El {
    pub fn class(self, names: &str) -> El {
        self.set_class_name(names);
        self
    }
    pub fn attr(self, name: &str, value: &str) -> El {
        let _ = self.set_attribute(name, value);
        self
    }
    pub fn tip(self, text: &str) -> El {
        self.attr("title", text)
    }
    pub fn html(self, html: &str) -> El {
        self.set_inner_html(html);
        self
    }
    pub fn off(self, disabled: bool) -> El {
        let _ = self.toggle_attribute_with_force("disabled", disabled);
        self
    }
    pub fn kid(self, kid: impl Kid) -> El {
        self.add(kid);
        self
    }
    pub fn add(&self, kid: impl Kid) {
        kid.join(self);
    }
    pub fn on<E: JsCast + 'static>(self, event: &str, mut f: impl FnMut(E) + 'static) -> El {
        let _ = self.add_event_listener_with_callback(event, &callback(move |e: Event| f(e.unchecked_into())));
        self
    }
    pub fn click(self, mut f: impl FnMut() + 'static) -> El {
        self.on("click", move |_: Event| f())
    }
    pub fn clear(&self) {
        self.set_text_content(None);
    }
    pub fn find(&self, selector: &str) -> Option<El> {
        self.query_selector(selector).ok().flatten().map(|e| El(e.unchecked_into()))
    }
    /// The same element as its own kind: an input, a select...
    pub fn is<T: JsCast + Clone>(&self) -> T {
        self.0.unchecked_ref::<T>().clone()
    }
    pub fn focus_soon(&self) {
        let me = self.clone();
        later(0, move || drop(me.focus()));
    }
}

/// `<button type="button">`
pub fn button(class: &str, label: &str) -> El {
    el("button").attr("type", "button").class(class).kid(label)
}

pub fn div(class: &str) -> El {
    el("div").class(class)
}

pub fn span(class: &str, text: &str) -> El {
    el("span").class(class).kid(text)
}

pub fn p(text: &str) -> El {
    el("p").kid(text)
}

/// To a page outside the app
pub fn link(class: &str, to: &str, text: &str) -> El {
    let a = el("a").attr("href", to).attr("target", "_blank").attr("rel", "noopener").kid(text);
    if class.is_empty() { a } else { a.class(class) }
}

/// Looks like a link, and does something here
pub fn link_to(text: &str, mut f: impl FnMut() + 'static) -> El {
    el("a").attr("href", "#").kid(text).on("click", move |e: Event| {
        e.prevent_default();
        f();
    })
}

/// `encodeURIComponent`
pub fn in_url(text: &str) -> String {
    js_sys::encode_uri_component(text).into()
}

/// A drop-down list of plain words
pub fn select(options: &[&str], value: &str, tip: &str) -> El {
    let s = el("select").class("field small").tip(tip);
    for o in options {
        let option = el("option").attr("value", o).kid(*o);
        s.add(if *o == value { option.attr("selected", "") } else { option });
    }
    s
}

/// A row of buttons of which one is pressed. `pick` gets the one you choose.
pub fn choices<T: Clone + PartialEq + 'static>(what: &str, options: &[(T, &str)], now: &T, pick: impl Fn(T) + Clone + 'static) -> El {
    let row = div("choices").attr("role", "group");
    let row = if what.is_empty() { row } else { row.attr("aria-label", what) };
    for (value, label) in options {
        let b = button("choice", label).attr("aria-pressed", if value == now { "true" } else { "false" });
        let (pick, value, mine, all) = (pick.clone(), value.clone(), b.clone(), row.clone());
        row.add(b.click(move || {
            let mut other = all.first_element_child();
            while let Some(o) = other {
                let _ = o.set_attribute("aria-pressed", if o == **mine { "true" } else { "false" });
                other = o.next_element_sibling();
            }
            pick(value.clone());
        }));
    }
    row
}

/// What can go inside an element
pub trait Kid {
    fn join(self, parent: &Node);
}
impl Kid for &El {
    fn join(self, parent: &Node) {
        let _ = parent.append_child(self);
    }
}
impl Kid for El {
    fn join(self, parent: &Node) {
        (&self).join(parent);
    }
}
impl Kid for &str {
    fn join(self, parent: &Node) {
        let _ = parent.append_child(&document().create_text_node(self));
    }
}
impl Kid for String {
    fn join(self, parent: &Node) {
        self.as_str().join(parent);
    }
}
impl Kid for &String {
    fn join(self, parent: &Node) {
        self.as_str().join(parent);
    }
}
impl<K: Kid> Kid for Option<K> {
    fn join(self, parent: &Node) {
        if let Some(k) = self {
            k.join(parent);
        }
    }
}
impl<K: Kid> Kid for Vec<K> {
    fn join(self, parent: &Node) {
        for k in self {
            k.join(parent);
        }
    }
}
macro_rules! several {
    ($($k:ident)+) => {
        impl<$($k: Kid),+> Kid for ($($k,)+) {
            #[allow(non_snake_case)]
            fn join(self, parent: &Node) {
                let ($($k,)+) = self;
                $($k.join(parent);)+
            }
        }
    };
}
several!(A B);
several!(A B C);
several!(A B C D);
several!(A B C D E);
several!(A B C D E F);
several!(A B C D E F G);
