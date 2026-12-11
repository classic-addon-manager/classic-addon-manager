//! The declaration form: every field of an addon's declaration, laid out as flat numbered sections.
//!
//! [`AddonDeclarationFields`] is a view over a [`DeclarationForm`] entity (the single source of truth: `form.form.values`).
//! It renders `form.schema` grouped by `field.section` under `01 Identity`-style headings: the icon tile beside alias
//! and name, the repo row (`github.com/` prefix + branch), tag chips for multi-choice fields (capped by `max_items`),
//! the keywords `TagsInput`, a switch card for checkboxes (Library also picks the Library tag), the dependencies
//! combobox (filled from the app-wide addon catalog) and the Ko-fi input.
//! Without a schema it renders the muted paragraph (`schema_error` or `Loading…`).
//!
//! * Text inputs / text areas / tag inputs are stateful entities created once, when the schema arrives, and keyed by field key.
//!   Typing pushes `WireValue`s into the form. Whenever the form changes (resume, revert, reset) the entities are updated
//!   only when their content differs, so there is no feedback loop and an unchanged value never clears the validation result.
//! * A field is a label row (required mark, `Edited` badge, counter), the control, its errors inline, its hint, and when
//!   it differs from the form's baseline, the baseline value with a `Revert` link. A gold bar marks an edited field, a
//!   red one a field with errors.
//! * Immutable fields locked after publish are left out: the editor header shows them.
//! * `scroll_to_field(key)` centres the field (its bounds are recorded every frame) and `scroll_to_section(title)`
//!   brings a section heading to the top of the `ScrollHandle` passed with `set_scroll_handle`.
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use cam_core::api::developer::{
    declaration::{bool_of, list_of, text_of},
    types::*,
};
use cam_ui::{
    components::{
        Combobox, ComboboxSide, CommandItem, Input, InputEvent, InputState, Switch, TagsChanged, TagsInput, Textarea,
        TextareaState, text_area, text_input_with_value,
    },
    icons,
    theme::{Tokens, TokensExt, TwText, alpha, radius, shadow_xs},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::{
    AnyElement, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription, Window, canvas, div,
    prelude::FluentBuilder as _, px, transparent_black,
};

use super::{
    form::{Baseline, DeclarationForm, LIBRARY_KEY, LIBRARY_TAG, LibraryTag},
    icon_picker::{self, IconChange},
};
use crate::state::{self, Load};
use crate::ui::icon_cache::icon_img;

/// Everything `render` reads from the form, copied once so the view can be borrowed mutably while building.
struct Snapshot {
    values: DeclarationValues,
    errors: FieldErrors,
    busy: bool,
    icon_url: Option<String>,
    changed: Vec<&'static str>,
    baseline: Option<Baseline>,
    library_tag: LibraryTag,
}

impl Snapshot {
    fn errs(&self, key: &str) -> Vec<String> {
        self.errors.get(key).cloned().unwrap_or_default()
    }

    fn changed(&self, key: &str) -> bool {
        self.changed.contains(&key)
    }

    /// The baseline value of a changed field, as text for the `Live: …` line.
    fn was(&self, key: &str, widget: Widget) -> Option<SharedString> {
        if !self.changed(key) {
            return None;
        }
        let base = &self.baseline.as_ref()?.form.values;
        let text = match widget {
            Widget::Checkbox => if bool_of(base, key) { "On" } else { "Off" }.to_owned(),
            Widget::EnumMulti | Widget::StringList => {
                let list = list_of(base, key);
                if list.is_empty() { "none".to_owned() } else { list.join(", ") }
            }
            Widget::Text | Widget::Textarea => {
                let text = text_of(base, key);
                if text.is_empty() { "empty".to_owned() } else { text.replace('\n', " ") }
            }
        };
        Some(text.into())
    }
}

/// One field: label row, control, inline errors, hint and the baseline line.
struct FieldSpec {
    key: String,
    label: SharedString,
    required: bool,
    /// Right side of the label row: a counter or a short note.
    aside: Option<SharedString>,
    /// The aside turns red (over a limit).
    aside_over: bool,
    hint: Option<AnyElement>,
    errors: Vec<String>,
    /// Clicking the label focuses this input.
    label_target: Option<FocusHandle>,
    changed: bool,
    /// Baseline value of a changed field.
    was: Option<SharedString>,
}

type BoundsMap = Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>;

pub struct AddonDeclarationFields {
    form: Entity<DeclarationForm>,
    locked_fields: Vec<String>,
    scroll: Option<ScrollHandle>,
    built: bool,
    inputs: HashMap<String, Entity<InputState>>,
    areas: HashMap<String, Entity<TextareaState>>,
    tags: HashMap<String, Entity<TagsInput>>,
    /// Last `(disabled, invalid)` pushed into each `TagsInput` (its setters notify, so only call them on change).
    tags_props: HashMap<String, (bool, bool)>,
    bounds: BoundsMap,
    _subs: Vec<Subscription>,
}

impl AddonDeclarationFields {
    pub fn new(
        form: Entity<DeclarationForm>,
        locked_fields: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = cx.observe_in(&form, window, |this, _form, window, cx| {
            this.ensure_widgets(window, cx);
            this.sync_from_form(window, cx);
            cx.notify();
        });
        let catalog = cx.observe(&state::catalog(cx), |_, _, cx| cx.notify());
        let mut this = Self {
            form,
            locked_fields,
            scroll: None,
            built: false,
            inputs: HashMap::new(),
            areas: HashMap::new(),
            tags: HashMap::new(),
            tags_props: HashMap::new(),
            bounds: Rc::default(),
            _subs: vec![observe, catalog],
        };
        this.ensure_widgets(window, cx);
        state::catalog::ensure(cx);
        this
    }

    /// Immutable schema fields listed here are locked: left out of the form.
    pub fn set_locked_fields(&mut self, locked_fields: Vec<String>, cx: &mut Context<Self>) {
        if self.locked_fields != locked_fields {
            self.locked_fields = locked_fields;
            self.apply_props(cx);
            cx.notify();
        }
    }

    /// The scroll container holding this view (needed by [`Self::scroll_to_field`] and [`Self::scroll_to_section`]).
    pub fn set_scroll_handle(&mut self, handle: ScrollHandle) {
        self.scroll = Some(handle);
    }

    /// Scrolls the field with this key to the center of the scroll container unless fully visible.
    pub fn scroll_to_field(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(handle) = &self.scroll else { return };
        let Some(target) = self.bounds.borrow().get(key).copied() else { return };
        let viewport = handle.bounds();
        if target.top() >= viewport.top() && target.bottom() <= viewport.bottom() {
            return;
        }
        let mut offset = handle.offset();
        let max = handle.max_offset();
        offset.y = (offset.y + viewport.center().y - target.center().y).clamp(-max.y, px(0.0));
        handle.set_offset(offset);
        cx.notify();
        window.refresh();
    }

    /// Scrolls so the heading of this section sits at the top of the scroll container.
    pub fn scroll_to_section(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(handle) = &self.scroll else { return };
        let Some(target) = self.bounds.borrow().get(&section_probe_key(title)).copied() else { return };
        let viewport = handle.bounds();
        let mut offset = handle.offset();
        let max = handle.max_offset();
        offset.y = (offset.y + viewport.top() - target.top() + px(18.0)).clamp(-max.y, px(0.0));
        handle.set_offset(offset);
        cx.notify();
        window.refresh();
    }

    // -----------------------------------------------------------------------------------------------------------------
    // Model sync
    // -----------------------------------------------------------------------------------------------------------------

    /// Creates the input entities once the schema is there.
    fn ensure_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.built {
            return;
        }
        let Some(schema) = self.form.read(cx).schema.clone() else { return };
        self.built = true;
        let has_repo = schema.fields.iter().any(|f| f.key == "repo");
        for field in &schema.fields {
            let key = field.key.clone();
            let initial = text_of(&self.form.read(cx).form.values, &key);
            match field.key.as_str() {
                "dependencies" => {}
                "repo" | "kofi" => self.create_input(
                    &key,
                    false,
                    if key == "repo" { "user/repo" } else { "username" },
                    initial,
                    window,
                    cx,
                ),
                "branch" if has_repo => self.create_input(&key, false, "main", initial, window, cx),
                _ => match field.widget {
                    Widget::Text => self.create_input(&key, false, "", initial, window, cx),
                    Widget::Textarea => self.create_input(&key, true, "", initial, window, cx),
                    Widget::StringList => self.create_tags(&key, window, cx),
                    Widget::EnumMulti | Widget::Checkbox => {}
                },
            }
        }
        self.apply_props(cx);
    }

    fn create_input(
        &mut self,
        key: &str,
        multiline: bool,
        placeholder: &'static str,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key_owned = key.to_owned();
        if multiline {
            let state = text_area(window, cx, placeholder);
            if !initial.is_empty() {
                state.update(cx, |s, cx| s.set_value(initial, window, cx));
            }
            let sub = cx.subscribe_in(&state, window, move |this, input, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.push_text(&key_owned, text, cx);
                }
            });
            self._subs.push(sub);
            self.areas.insert(key.to_owned(), state);
        } else {
            let state = text_input_with_value(window, cx, placeholder, initial);
            let sub = cx.subscribe_in(&state, window, move |this, input, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.push_text(&key_owned, text, cx);
                }
            });
            self._subs.push(sub);
            self.inputs.insert(key.to_owned(), state);
        }
    }

    fn create_tags(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let initial: Vec<SharedString> =
            list_of(&self.form.read(cx).form.values, key).into_iter().map(Into::into).collect();
        let tags = cx.new(|cx| TagsInput::new(window, cx, ""));
        tags.update(cx, |t, cx| t.set_values(initial, cx));
        let key_owned = key.to_owned();
        let sub = cx.subscribe(&tags, move |this, _, ev: &TagsChanged, cx| {
            this.push_list(&key_owned, ev.0.iter().map(|s| s.to_string()).collect(), cx);
        });
        self._subs.push(sub);
        self.tags.insert(key.to_owned(), tags);
    }

    /// Input -> form (no-op when the form already holds this text, e.g. after a form -> input push).
    fn push_text(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        if text_of(&self.form.read(cx).form.values, key) == text {
            return;
        }
        self.form.update(cx, |f, cx| f.set_value(key, WireValue::Text(text), cx));
    }

    fn push_list(&mut self, key: &str, list: Vec<String>, cx: &mut Context<Self>) {
        if list_of(&self.form.read(cx).form.values, key) == list {
            return;
        }
        self.form.update(cx, |f, cx| f.set_value(key, WireValue::List(list), cx));
    }

    /// Form -> inputs, only where the content differs.
    fn sync_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values = self.form.read(cx).form.values.clone();
        let inputs: Vec<(String, Entity<InputState>)> =
            self.inputs.iter().map(|(k, s)| (k.clone(), s.clone())).collect();
        for (key, state) in inputs {
            let want = text_of(&values, &key);
            if state.read(cx).value().as_ref() != want.as_str() {
                state.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
        let areas: Vec<(String, Entity<TextareaState>)> =
            self.areas.iter().map(|(k, s)| (k.clone(), s.clone())).collect();
        for (key, state) in areas {
            let want = text_of(&values, &key);
            if state.read(cx).value().as_ref() != want.as_str() {
                state.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
        let tags: Vec<(String, Entity<TagsInput>)> = self.tags.iter().map(|(k, s)| (k.clone(), s.clone())).collect();
        for (key, entity) in tags {
            let want = list_of(&values, &key);
            let differs = {
                let have = entity.read(cx).values();
                have.len() != want.len() || have.iter().zip(&want).any(|(a, b)| a.as_ref() != b.as_str())
            };
            if differs {
                entity.update(cx, |t, cx| t.set_values(want.into_iter().map(Into::into).collect(), cx));
            }
        }
        self.apply_props(cx);
    }

    fn is_locked(&self, field: &SchemaField) -> bool {
        field.immutable && self.locked_fields.contains(&field.key)
    }

    /// Pushes `disabled` / `invalid` into the `TagsInput` entities (the other widgets get them at render time).
    fn apply_props(&mut self, cx: &mut Context<Self>) {
        let (busy, schema, errors) = {
            let f = self.form.read(cx);
            (f.busy(), f.schema.clone(), f.field_errors.clone())
        };
        let Some(schema) = schema else { return };
        for field in &schema.fields {
            let Some(entity) = self.tags.get(&field.key).cloned() else { continue };
            let props = (busy || self.is_locked(field), errors.get(&field.key).is_some_and(|e| !e.is_empty()));
            let last = self.tags_props.get(&field.key).copied();
            if last.map(|l| l.0) != Some(props.0) {
                entity.update(cx, |t, cx| t.set_disabled(props.0, cx));
            }
            if last.map(|l| l.1) != Some(props.1) {
                entity.update(cx, |t, cx| t.set_invalid(props.1, cx));
            }
            self.tags_props.insert(field.key.clone(), props);
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // Shared chrome
    // -----------------------------------------------------------------------------------------------------------------

    /// Records the bounds of its (relative) parent every frame, for `scroll_to_field` / `scroll_to_section`.
    fn probe(&self, key: SharedString) -> AnyElement {
        let map = self.bounds.clone();
        canvas(
            move |bounds, _, _| {
                map.borrow_mut().insert(key, bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// A field's spec with the shared parts filled in from the snapshot.
    fn spec(&self, field: &SchemaField, snap: &Snapshot, label_target: Option<FocusHandle>) -> FieldSpec {
        let key = field.key.as_str();
        FieldSpec {
            key: field.key.clone(),
            label: field.label.clone().into(),
            required: field.required,
            aside: None,
            aside_over: false,
            hint: field.hint.clone().map(|h| h.into_any_element()),
            errors: snap.errs(key),
            label_target,
            changed: snap.changed(key),
            was: snap.was(key, field.widget),
        }
    }

    /// The field wrapper: label row, control, errors, hint, baseline line, and the edited / error bar.
    fn field(&self, spec: FieldSpec, control: AnyElement, snap: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let FieldSpec { key, label, required, aside, aside_over, hint, errors, label_target, changed, was } = spec;
        let invalid = !errors.is_empty();
        let bar = if invalid { Some(t.destructive) } else { changed.then_some(t.primary) };
        let base_label = snap.baseline.as_ref().map_or("Live", |b| b.label);

        let label_el = div()
            .id(SharedString::from(format!("label-{key}")))
            .test_support()
            .text_px_tw(12.5)
            .font_weight(FontWeight::MEDIUM)
            .text_color(alpha(t.foreground, 0.92))
            .child(label)
            .when_some(label_target, |d, handle| {
                d.cursor_pointer().on_click(move |_, window, cx| window.focus(&handle, cx))
            });
        let label_row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .child(label_el)
            .when(required, |d| d.child(div().text_px_tw(12.5).text_color(alpha(t.primary, 0.75)).child("*")))
            .when(changed, |d| d.child(edited_badge(&t)))
            .when_some(aside, |d, aside| {
                d.child(
                    div()
                        .ml_auto()
                        .flex_none()
                        .text_px_tw(11.5)
                        .text_color(if aside_over { t.destructive } else { t.muted_foreground })
                        .child(aside),
                )
            });

        let form = self.form.clone();
        let revert_key = key.clone();
        let revert_id = key.clone();
        let was_line = was.map(|value| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .text_px_tw(11.5)
                .text_color(t.muted_foreground)
                .child(div().flex_none().child(format!("{base_label}:")))
                .child(div().min_w_0().flex_shrink(1.0).truncate().text_color(alpha(t.foreground, 0.6)).child(value))
                .child(revert_link(&revert_id, snap.busy, &t, move |_, cx| {
                    form.update(cx, |f, cx| f.revert(&revert_key, cx));
                }))
        });

        div()
            .id(SharedString::from(format!("field-{key}")))
            .relative()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .min_w_0()
            .when_some(bar, |d, color| {
                d.child(
                    div().absolute().left(px(-12.0)).top(px(2.0)).bottom(px(2.0)).w(px(2.0)).rounded_full().bg(color),
                )
            })
            .child(label_row)
            .child(div().relative().min_w_0().child(control).child(self.probe(key.clone().into())))
            .children(errors.into_iter().map(|message| error_line(message, &t)))
            .children(hint.map(|hint| div().text_px_tw(11.5).text_color(t.muted_foreground).child(hint)))
            .children(was_line)
            .into_any_element()
    }

    // -----------------------------------------------------------------------------------------------------------------
    // Fields
    // -----------------------------------------------------------------------------------------------------------------

    fn render_field(
        &mut self,
        field: &SchemaField,
        branch: Option<&SchemaField>,
        snap: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match field.key.as_str() {
            "repo" => self.repo_row(field, branch, snap, window, cx),
            "dependencies" => self.dependencies_field(field, snap, cx),
            "kofi" => self.kofi_field(field, snap, cx),
            _ => self.generic_field(field, snap, cx),
        }
    }

    fn generic_field(&mut self, field: &SchemaField, snap: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let key = field.key.as_str();
        let invalid = !snap.errs(key).is_empty();
        let disabled = snap.busy || self.is_locked(field);

        match field.widget {
            Widget::Checkbox => self.switch_field(field, snap, disabled, cx),
            Widget::EnumMulti => self.chips_field(field, snap, disabled, cx),
            Widget::StringList => {
                let Some(tags) = self.tags.get(key).cloned() else { return div().into_any_element() };
                let mut spec = self.spec(field, snap, None);
                if let Some(max) = field.joined_max_length {
                    let sep = field.joined_separator.as_deref().unwrap_or(" ");
                    let joined = list_of(&snap.values, key).join(sep);
                    // Counted the way the server checks it, shown without a unit: players think in characters, and
                    // for the ASCII keywords are written in, bytes and characters are the same.
                    let used = match field.length_unit {
                        Some(LengthUnit::Bytes) => joined.len(),
                        _ => joined.chars().count(),
                    };
                    spec.aside = Some(format!("{used} / {max}").into());
                    spec.aside_over = used > max;
                }
                self.field(spec, tags.into_any_element(), snap, cx)
            }
            Widget::Text | Widget::Textarea => {
                let control_state = if field.widget == Widget::Textarea {
                    self.areas.get(key).cloned().map(|state| {
                        (
                            state.focus_handle(cx),
                            Textarea::new(&state).disabled(disabled).invalid(invalid).into_any_element(),
                        )
                    })
                } else {
                    self.inputs.get(key).cloned().map(|state| {
                        (
                            state.focus_handle(cx),
                            Input::new(&state).disabled(disabled).invalid(invalid).into_any_element(),
                        )
                    })
                };
                let Some((handle, control)) = control_state else { return div().into_any_element() };
                let mut spec = self.spec(field, snap, Some(handle));
                let chars = text_of(&snap.values, key).chars().count();
                spec.aside = match (key, field.widget, field.max_length) {
                    ("alias", ..) => Some("Shown to players".into()),
                    (_, _, _) if field.immutable => Some("Locked after publish".into()),
                    (_, Widget::Textarea, Some(max)) => {
                        spec.aside_over = chars > max;
                        Some(format!("{chars} / {max}").into())
                    }
                    (_, Widget::Textarea, None) => Some(format!("{chars} chars").into()),
                    _ => None,
                };
                self.field(spec, control, snap, cx)
            }
        }
    }

    /// Multi-choice field as chips. Against a baseline, added chips get a `+` and removed ones stay as struck-through
    /// dashed chips. While Library is checked without its tag, the Library chip is dashed gold.
    fn chips_field(
        &mut self,
        field: &SchemaField,
        snap: &Snapshot,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.tokens();
        let key = field.key.as_str();
        let selected = list_of(&snap.values, key);
        let base = snap.baseline.as_ref().map(|b| list_of(&b.form.values, key));
        let max = field.max_items.filter(|&m| m > 0);
        let full = max.is_some_and(|m| selected.len() >= m);
        let wants_library = matches!(snap.library_tag, LibraryTag::Missing { .. });

        let chips = field.enum_values.iter().cloned().enumerate().map(|(ix, option)| {
            let on = selected.contains(&option);
            let in_base = base.as_ref().is_some_and(|b| b.contains(&option));
            let added = on && base.is_some() && !in_base;
            let removed = !on && in_base;
            let wanted = !on && wants_library && option == LIBRARY_TAG;
            let blocked = disabled || (!on && full);
            let (fg, bg, border) = if on {
                (t.primary, alpha(t.primary, 0.14), alpha(t.primary, 0.5))
            } else if wanted {
                (alpha(t.primary, 0.9), transparent_black(), alpha(t.primary, 0.6))
            } else if removed {
                (t.muted_foreground, transparent_black(), alpha(t.muted_foreground, 0.45))
            } else {
                (alpha(t.foreground, 0.78), alpha(t.foreground, 0.03), t.border)
            };
            let hover_border = alpha(t.foreground, 0.3);
            let (form, key_owned, opt) = (self.form.clone(), field.key.clone(), option.clone());
            div()
                .id(SharedString::from(format!("enum-{key}-{ix}")))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(3.0))
                .h(px(26.0))
                .px(px(10.0))
                .rounded_full()
                .border_1()
                .border_color(border)
                .when(wanted || removed, |d| d.border_dashed())
                .bg(bg)
                .text_xs_tw()
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .when(removed, |d| d.line_through())
                .when(blocked && !on, |d| d.opacity(if wanted { 0.85 } else { 0.4 }))
                .when(!blocked, |d| {
                    d.cursor_pointer().hover(move |s| s.border_color(hover_border)).on_click(move |_, _, cx| {
                        let opt = opt.clone();
                        form.update(cx, |f, cx| {
                            f.update_value(
                                &key_owned,
                                move |prev| {
                                    let mut list = match prev {
                                        Some(WireValue::List(l)) => l.clone(),
                                        _ => Vec::new(),
                                    };
                                    if list.contains(&opt) {
                                        list.retain(|item| *item != opt);
                                    } else if max.is_none_or(|m| list.len() < m) {
                                        list.push(opt);
                                    }
                                    WireValue::List(list)
                                },
                                cx,
                            )
                        });
                    })
                })
                .when(added, |d| d.child("+"))
                .child(option)
                .test_support()
        });
        let mut spec = self.spec(field, snap, None);
        spec.aside = max.map(|m| format!("{} of {m}", selected.len()).into());
        let group = div().flex().flex_wrap().gap(px(6.0)).children(chips);
        self.field(spec, group.into_any_element(), snap, cx)
    }

    /// Checkbox field as a switch card. The Library checkbox also picks or drops the Library tag, and says so when the
    /// tags are full.
    fn switch_field(
        &mut self,
        field: &SchemaField,
        snap: &Snapshot,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.tokens();
        let key = field.key.clone();
        let on = bool_of(&snap.values, &key);
        let toggle = {
            let (form, key) = (self.form.clone(), key.clone());
            move |checked: bool, cx: &mut gpui_kit::App| {
                form.update(cx, |f, cx| {
                    if key == LIBRARY_KEY {
                        f.set_library(checked, cx);
                    } else {
                        f.set_value(&key, WireValue::Bool(checked), cx);
                    }
                })
            }
        };
        let toggle_switch = toggle.clone();
        let title = if key == LIBRARY_KEY { "This addon is a library".to_owned() } else { field.label.clone() };
        let card = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .rounded(radius::LG)
            .border_1()
            .border_color(t.border)
            .bg(alpha(t.card, 0.4))
            .px(px(12.0))
            .py(px(10.0))
            .when(disabled, |d| d.opacity(0.6))
            .child(
                Switch::new(SharedString::from(format!("addon-{key}")))
                    .checked(on)
                    .disabled(disabled)
                    .on_change(move |checked, _, cx| toggle_switch(*checked, cx)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("addon-{key}-text")))
                    .min_w_0()
                    .flex_1()
                    .when(!disabled, |d| d.cursor_pointer().on_click(move |_, _, cx| toggle(!on, cx)))
                    .child(div().text_px_tw(12.5).font_weight(FontWeight::MEDIUM).child(title))
                    .children(
                        field
                            .hint
                            .clone()
                            .map(|h| div().mt(px(1.0)).text_px_tw(11.5).text_color(t.muted_foreground).child(h)),
                    )
                    .test_support(),
            );

        let note = (key == LIBRARY_KEY).then(|| match snap.library_tag {
            // With the tags full, the dashed Library chip is enough.
            LibraryTag::Fine | LibraryTag::Missing { room: false, .. } => None,
            LibraryTag::Missing { room: true, .. } => {
                let form = self.form.clone();
                let primary = t.primary;
                Some(
                    library_note(&t)
                        .child(div().min_w_0().child(format!("The {LIBRARY_TAG} tag isn't selected.")))
                        .child(
                            div()
                                .id("add-library-tag")
                                .flex_none()
                                .font_weight(FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .hover(move |s| s.text_color(primary).underline())
                                .on_click(move |_, _, cx| form.update(cx, |f, cx| f.add_library_tag(cx)))
                                .child(format!("Add {LIBRARY_TAG} tag"))
                                .test_support(),
                        )
                        .into_any_element(),
                )
            }
        });

        let mut spec = self.spec(field, snap, None);
        spec.hint = note.flatten();
        self.field(spec, card.into_any_element(), snap, cx)
    }

    fn repo_row(
        &mut self,
        field: &SchemaField,
        branch: Option<&SchemaField>,
        snap: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.tokens();
        let mut repo_field = div().flex_1().min_w_0();
        if let Some(state) = self.inputs.get("repo").cloned() {
            let invalid = !snap.errs("repo").is_empty();
            let focused = state.focus_handle(cx).is_focused(window);
            let border = match (invalid, focused && !snap.busy) {
                (true, _) => t.destructive,
                (false, true) => t.ring,
                (false, false) => t.input,
            };
            let container = div()
                .flex()
                .h(px(36.0))
                .overflow_hidden()
                .rounded(radius::MD)
                .border_1()
                .border_color(border)
                .bg(alpha(t.input, 0.3))
                .shadow(shadow_xs())
                .child(prefix_cell(Some(icons::GITHUB), "github.com/", &t))
                .child(
                    Input::new(&state)
                        .disabled(snap.busy)
                        .invalid(invalid)
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .rounded(px(0.0))
                        .border_0()
                        .bg(transparent_black())
                        .shadow(Vec::new()),
                );
            let spec = self.spec(field, snap, Some(state.focus_handle(cx)));
            repo_field = repo_field.child(self.field(spec, container.into_any_element(), snap, cx));
        }
        let mut branch_cell = div().w(px(160.0)).flex_none();
        if let (Some(branch), Some(state)) = (branch, self.inputs.get("branch").cloned()) {
            let invalid = !snap.errs("branch").is_empty();
            let mut spec = self.spec(branch, snap, Some(state.focus_handle(cx)));
            spec.hint = None;
            let control = Input::new(&state)
                .prefix_icon(icons::GIT_BRANCH)
                .pl(px(32.0))
                .disabled(snap.busy)
                .invalid(invalid)
                .into_any_element();
            branch_cell = branch_cell.child(self.field(spec, control, snap, cx));
        }
        div().flex().gap(px(12.0)).child(repo_field).child(branch_cell).into_any_element()
    }

    fn kofi_field(&mut self, field: &SchemaField, snap: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let Some(state) = self.inputs.get("kofi").cloned() else { return div().into_any_element() };
        let invalid = !snap.errs("kofi").is_empty();
        let kofi = text_of(&snap.values, "kofi");
        let kofi = kofi.trim();
        let hint = if kofi.is_empty() {
            div().child("Optional. Adds a support link to your listing.").into_any_element()
        } else {
            let url = format!("https://ko-fi.com/{kofi}");
            let primary = t.primary;
            div()
                .flex()
                .flex_wrap()
                .child("Players can support you at")
                .child(div().w(px(3.0)))
                .child(
                    div()
                        .id("kofi-link")
                        .cursor_pointer()
                        .text_color(primary)
                        .hover(move |s| s.text_color(primary).underline())
                        .on_click(move |_, _, cx| cx.open_url(&url))
                        .child(format!("ko-fi.com/{kofi}")),
                )
                .child(".")
                .into_any_element()
        };
        let mut spec = self.spec(field, snap, Some(state.focus_handle(cx)));
        spec.hint = Some(hint);
        let control = Input::new(&state)
            .prefix(div().text_sm_tw().text_color(t.muted_foreground).child("ko-fi.com/"))
            .disabled(snap.busy)
            .invalid(invalid)
            .into_any_element();
        self.field(spec, control, snap, cx)
    }

    fn dependencies_field(&mut self, field: &SchemaField, snap: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let errors = snap.errs("dependencies");
        let selected: Vec<SharedString> = list_of(&snap.values, "dependencies").into_iter().map(Into::into).collect();
        let (form, busy) = (self.form.clone(), snap.busy);
        let mut combobox = Combobox::new("addon-dependencies")
            .multiple(true)
            .selected(selected)
            .placeholder("Select addons")
            .search_placeholder("Search addons…")
            .empty_text("")
            .side(ComboboxSide::Top)
            .invalid(!errors.is_empty())
            .disabled(busy)
            .on_change(move |names, _, cx| {
                let list = names.iter().map(|n| n.to_string()).collect();
                form.update(cx, |f, cx| f.set_value("dependencies", WireValue::List(list), cx));
            });
        combobox = match state::catalog::load(cx) {
            Load::Idle | Load::Pending => combobox.status("Loading addons…"),
            Load::Failed(_) => combobox.status("Couldn't load addons.").status_action("Retry", move |_, cx| {
                if !busy {
                    state::catalog::refresh(cx).detach();
                }
            }),
            Load::Ready(catalog) if catalog.addons().is_empty() => combobox.status("No addons available."),
            // From `&str`: names and aliases that fit inline in a `SharedString` allocate nothing, and a longer name
            // is shared by the value and the keywords.
            Load::Ready(catalog) => combobox.items(catalog.addons().iter().map(|m| {
                let name = SharedString::from(m.name.as_str());
                CommandItem::new(name.clone(), m.alias.as_str()).keywords(name)
            })),
        };
        let spec = self.spec(field, snap, None);
        self.field(spec, combobox.into_any_element(), snap, cx)
    }

    /// The 84 px icon tile: the icon or an `Add icon` drop target. Clicking opens the icon picker.
    fn icon_tile(&mut self, snap: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let url = snap.icon_url.as_deref().filter(|u| !u.is_empty()).map(str::to_owned);
        let has_icon = url.is_some();
        let errors = snap.errs("icon");
        let invalid = !errors.is_empty();
        let changed = snap.changed("icon");
        let content = match url {
            Some(url) => {
                let (image, shown) = icon_img(SharedString::from(url), cx);
                // Content masks clip square, so the image carries the tile's inner corner radius itself.
                div()
                    .size_full()
                    .overflow_hidden()
                    .rounded(radius::XL - px(1.0))
                    .child(image.size(px(82.0)).rounded(radius::XL - px(1.0)).object_fit(ObjectFit::Cover))
                    .children(shown)
                    .into_any_element()
            }
            None => div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .size_full()
                .text_color(t.muted_foreground)
                .child(Icon::new(icons::IMAGE_PLUS).size(px(20.0)))
                .child(div().text_px_tw(10.5).child("Add icon"))
                .into_any_element(),
        };
        let (form, current, busy) = (self.form.clone(), snap.icon_url.clone(), snap.busy);
        let border = if invalid {
            t.destructive
        } else if changed {
            alpha(t.primary, 0.7)
        } else if has_icon {
            t.border
        } else {
            alpha(t.muted_foreground, 0.4)
        };
        let hover_border = alpha(t.primary, 0.6);
        let tile = div()
            .id("addon-icon-change")
            .relative()
            .size(px(84.0))
            .rounded(radius::XL)
            .border_1()
            .border_color(border)
            .when(!has_icon, |d| d.border_dashed())
            .bg(alpha(t.card, 0.5))
            .child(content)
            .when(has_icon, |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(-6.0))
                        .bottom(px(-6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(24.0))
                        .rounded_full()
                        .border_1()
                        .border_color(t.border)
                        .bg(t.popover)
                        .text_color(t.foreground)
                        .child(Icon::new(icons::UPLOAD).size(px(12.0))),
                )
            })
            .when(!busy, |d| {
                d.cursor_pointer().hover(move |s| s.border_color(hover_border)).on_click(move |_, window, cx| {
                    let form = form.clone();
                    icon_picker::open(window, cx, current.clone(), move |change, _window, cx| {
                        form.update(cx, |f, cx| match change {
                            IconChange::Removed => f.set_icon(Some(String::new()), None, cx),
                            IconChange::Uploaded { asset_id, url } => f.set_icon(Some(asset_id), Some(url), cx),
                        })
                    });
                })
            })
            .test_support();
        let form = self.form.clone();
        div()
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .items_center()
            .gap(px(6.0))
            .w(px(84.0))
            .child(tile)
            .child(
                div()
                    .text_center()
                    .text_px_tw(10.5)
                    .line_height(px(14.0))
                    .text_color(t.muted_foreground)
                    .child(div().child("PNG · 1:1"))
                    .child(div().child("50×50 – 3 MB")),
            )
            .children(errors.into_iter().map(|m| error_line(m, &t)))
            .when(changed, |d| {
                d.child(revert_link("icon", busy, &t, move |_, cx| form.update(cx, |f, cx| f.revert("icon", cx))))
            })
            .child(self.probe("icon".into()))
            .into_any_element()
    }

    /// Identity: the icon tile beside alias and name (or author when the name is locked), then the other fields.
    fn identity_rows(
        &mut self,
        fields: &[&SchemaField],
        snap: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let beside_second = if fields.iter().any(|f| f.key == "name") { "name" } else { "author" };
        let beside: Vec<&SchemaField> =
            ["alias", beside_second].iter().filter_map(|k| fields.iter().copied().find(|f| f.key == *k)).collect();
        let mut column = Vec::new();
        for field in &beside {
            column.push(self.render_field(field, None, snap, window, cx));
        }
        let mut rows = vec![
            div()
                .flex()
                .items_start()
                .gap(px(16.0))
                .child(self.icon_tile(snap, cx))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(14.0)).children(column))
                .into_any_element(),
        ];
        for field in fields.iter().filter(|f| !beside.iter().any(|b| b.key == f.key)) {
            rows.push(self.render_field(field, None, snap, window, cx));
        }
        rows
    }
}

/// Bounds key of a section heading.
fn section_probe_key(title: &str) -> SharedString {
    format!("section:{title}").into()
}

fn edited_badge(t: &Tokens) -> impl IntoElement {
    div()
        .flex_none()
        .rounded(radius::SM)
        .bg(alpha(t.primary, 0.12))
        .px(px(5.0))
        .py(px(1.0))
        .text_px_tw(10.5)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.primary)
        .child("Edited")
}

fn error_line(message: String, t: &Tokens) -> impl IntoElement {
    div()
        .flex()
        .items_start()
        .gap(px(5.0))
        .text_px_tw(11.5)
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.destructive)
        .child(Icon::new(icons::CIRCLE_ALERT).size(px(12.0)).mt(px(2.0)).flex_none())
        .child(div().min_w_0().child(message))
}

fn revert_link(
    key: &str,
    busy: bool,
    t: &Tokens,
    on_click: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> impl IntoElement {
    let primary = t.primary;
    div()
        .id(SharedString::from(format!("revert-{key}")))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .text_px_tw(11.5)
        .font_weight(FontWeight::MEDIUM)
        .text_color(alpha(primary, 0.9))
        .when(busy, |d| d.opacity(0.5))
        .when(!busy, |d| {
            d.cursor_pointer()
                .hover(move |s| s.text_color(primary).underline())
                .on_click(move |_, window, cx| on_click(window, cx))
        })
        .child(Icon::new(icons::UNDO_2).size(px(12.0)))
        .child("Revert")
        .test_support()
}

fn library_note(t: &Tokens) -> gpui_kit::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .text_color(alpha(t.primary, 0.9))
        .child(Icon::new(icons::INFO).size(px(12.0)).flex_none())
}

fn prefix_cell(icon: Option<icons::Lucide>, text: &'static str, t: &Tokens) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .border_r_1()
        .border_color(t.input)
        .px(px(10.0))
        .text_sm_tw()
        .text_color(t.muted_foreground)
        .children(icon.map(|i| Icon::new(i).size(px(14.0))))
        .child(text)
}

impl Render for AddonDeclarationFields {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let (schema, snap, schema_error) = {
            let f = self.form.read(cx);
            (
                f.schema.clone(),
                Snapshot {
                    values: f.form.values.clone(),
                    errors: f.field_errors.clone(),
                    busy: f.busy(),
                    icon_url: f.form.icon_url.clone(),
                    changed: f.changed_keys(),
                    baseline: f.baseline().cloned(),
                    library_tag: f.library_tag(),
                },
                f.schema_error.clone(),
            )
        };
        let Some(schema) = schema else {
            return div()
                .text_sm_tw()
                .text_color(t.muted_foreground)
                .child(schema_error.unwrap_or_else(|| "Loading…".to_owned()))
                .into_any_element();
        };
        self.ensure_widgets(window, cx);

        let has_repo = schema.fields.iter().any(|f| f.key == "repo");
        let branch_field = schema.fields.iter().find(|f| f.key == "branch");
        let mut sections: Vec<(&str, Vec<&SchemaField>)> = Vec::new();
        for field in &schema.fields {
            if (field.key == "branch" && has_repo) || self.is_locked(field) {
                continue;
            }
            match sections.iter_mut().find(|(name, _)| *name == field.section) {
                Some((_, list)) => list.push(field),
                None => sections.push((field.section.as_str(), vec![field])),
            }
        }

        let mut section_els = Vec::new();
        for (ix, (title, fields)) in sections.into_iter().enumerate() {
            let optional = fields.iter().all(|f| !f.required);
            let rows = if fields.iter().any(|f| f.key == "alias") {
                self.identity_rows(&fields, &snap, window, cx)
            } else {
                fields.iter().map(|field| self.render_field(field, branch_field, &snap, window, cx)).collect()
            };
            let heading = div()
                .relative()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .font_mono_tw()
                        .text_px_tw(11.0)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(alpha(t.primary, 0.6))
                        .child(format!("{:02}", ix + 1)),
                )
                .child(div().text_sm_tw().font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
                .when(optional, |d| {
                    d.child(div().text_px_tw(11.0).text_color(t.muted_foreground).child("Not required"))
                })
                .child(div().flex_1().h(px(1.0)).bg(t.border))
                .child(self.probe(section_probe_key(title)));
            section_els.push(div().flex().flex_col().gap(px(14.0)).child(heading).children(rows));
        }
        div().flex().flex_col().gap(px(28.0)).children(section_els).into_any_element()
    }
}
