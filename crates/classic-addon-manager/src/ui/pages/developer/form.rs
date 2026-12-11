//! State of the declaration editor: values, the comparison with the live (or submitted) values, dirty check,
//! validation and submit flow.
use cam_core::api::ApiError;
use cam_core::api::developer::{
    self, SubmitAddonResult, ValidateResult,
    declaration::{PublishFormState, bool_of, is_publish_form_dirty, list_of, value_differs, values_to_form},
    types::*,
};
use cam_ui::{icons, toast};
use gpui_kit::{Context, EventEmitter};

use super::queries::DevQueries;
use crate::state::run_blocking;

/// The checkbox that marks an addon as a library, and the tag it adds.
pub const LIBRARY_KEY: &str = "library";
pub const TAGS_KEY: &str = "tags";
pub const LIBRARY_TAG: &str = "Library";

/// What the editor compares the form with to mark edited fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Baseline {
    pub form: PublishFormState,
    /// `Live` for a public addon, `Approved` for one not public yet, `Submitted` for a submission.
    pub label: &'static str,
}

/// The Library tag while the Library checkbox is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryTag {
    /// Checkbox off, the tag selected, or no such tag in the schema.
    Fine,
    /// Checkbox on but the tag isn't selected. `room`: the tags field can take one more.
    Missing { room: bool, max: usize },
}

/// The fields in the order they appear on the form.
pub const FORM_FIELD_ORDER: [&str; 12] = [
    "name",
    "alias",
    "icon",
    "description",
    "author",
    "repo",
    "branch",
    "tags",
    "keywords",
    "dependencies",
    "library",
    "kofi",
];

pub fn has_error(errors: &FieldErrors, key: &str) -> bool {
    errors.get(key).is_some_and(|e| !e.is_empty())
}

/// The tags after the Library checkbox turns `on` or off: on adds the Library tag while there are fewer than `max`
/// tags, off removes it.
pub fn library_tags(mut tags: Vec<String>, on: bool, max: Option<usize>) -> Vec<String> {
    let has = tags.iter().any(|t| t == LIBRARY_TAG);
    if on && !has && max.is_none_or(|m| tags.len() < m) {
        tags.push(LIBRARY_TAG.to_owned());
    } else if !on {
        tags.retain(|t| t != LIBRARY_TAG);
    }
    tags
}

/// No value: absent, blank text, an empty list or `false`.
pub fn is_blank(value: Option<&WireValue>) -> bool {
    match value {
        None => true,
        Some(WireValue::Text(s)) => s.trim().is_empty(),
        Some(WireValue::List(l)) => l.is_empty(),
        Some(WireValue::Bool(b)) => !b,
    }
}

/// First field (in form order) with errors.
pub fn first_error_key(errors: &FieldErrors) -> Option<&'static str> {
    FORM_FIELD_ORDER.iter().copied().find(|k| has_error(errors, k))
}

/// Events for the owner of a [`DeclarationForm`].
#[derive(Clone, Debug, PartialEq)]
pub enum FormEvent {
    /// The submission was created or updated, and the success toast was already shown.
    Submitted,
    /// An existing submission was loaded into the form.
    Resumed(DeclarationKind),
    /// Validation failed: bring this field, the first one in `FORM_FIELD_ORDER` with errors, into view.
    ScrollToError(&'static str),
}

/// All state and actions of the declaration editor. Own it in an `Entity` and observe it.
pub struct DeclarationForm {
    pub form: PublishFormState,
    /// Baseline for the dirty check.
    initial: PublishFormState,
    /// Values the edited-field markers compare with, `None` for a new addon.
    baseline: Option<Baseline>,
    initial_submission_id: Option<i64>,
    /// Submission being revised, `None` creates a new submission.
    pub submission_id: Option<i64>,
    pub already_open_id: Option<i64>,
    pub validating: bool,
    pub validated: bool,
    pub submitting: bool,
    pub resuming: bool,
    pub editable: bool,
    pub field_errors: FieldErrors,
    pub validation_error: bool,
    pub publish_error: Option<String>,
    pub schema: Option<AddonSchema>,
    pub schema_error: Option<String>,
}

impl EventEmitter<FormEvent> for DeclarationForm {}

impl DeclarationForm {
    pub fn new(
        initial: PublishFormState,
        initial_submission_id: Option<i64>,
        baseline: Option<Baseline>,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = Self {
            form: initial.clone(),
            initial,
            baseline,
            initial_submission_id,
            submission_id: initial_submission_id,
            already_open_id: None,
            validating: false,
            validated: false,
            submitting: false,
            resuming: false,
            editable: true,
            field_errors: FieldErrors::new(),
            validation_error: false,
            publish_error: None,
            schema: None,
            schema_error: None,
        };
        let schema = DevQueries::fetch_schema(cx);
        cx.spawn(async move |this, cx| {
            let result = schema.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(SchemaDoc::Supported(schema)) => {
                        let mut values = developer::schema_zero_values(&schema);
                        values.extend(std::mem::take(&mut this.form.values));
                        this.form.values = values;
                        this.schema = Some(schema);
                    }
                    Ok(SchemaDoc::Unsupported) => this.schema_error = Some(developer::UNSUPPORTED_SCHEMA.into()),
                    Err(e) => this.schema_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        this
    }

    pub fn busy(&self) -> bool {
        self.validating || self.submitting || self.resuming || !self.editable
    }

    pub fn dirty(&self) -> bool {
        self.submission_id != self.initial_submission_id || is_publish_form_dirty(&self.form, &self.initial)
    }

    pub fn has_field_errors(&self) -> bool {
        FORM_FIELD_ORDER.iter().any(|k| has_error(&self.field_errors, k))
    }

    /// Fields with errors, in form order.
    pub fn error_keys(&self) -> Vec<&'static str> {
        FORM_FIELD_ORDER.iter().copied().filter(|k| has_error(&self.field_errors, k)).collect()
    }

    /// Brings the first field with errors into view.
    pub fn reveal_first_error(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = first_error_key(&self.field_errors) {
            cx.emit(FormEvent::ScrollToError(key));
        }
    }

    pub fn baseline(&self) -> Option<&Baseline> {
        self.baseline.as_ref()
    }

    /// Whether this field differs from the baseline. Always `false` without a baseline.
    pub fn changed(&self, key: &str) -> bool {
        let Some(base) = &self.baseline else { return false };
        if key == "icon" {
            return self.form.icon_asset_id.is_some() && self.form.icon_url != base.form.icon_url;
        }
        value_differs(self.form.values.get(key), base.form.values.get(key))
    }

    /// Fields that differ from the baseline, in form order.
    pub fn changed_keys(&self) -> Vec<&'static str> {
        FORM_FIELD_ORDER.iter().copied().filter(|k| self.changed(k)).collect()
    }

    /// Puts the baseline value of this field back.
    pub fn revert(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(base) = self.baseline.clone() else { return };
        match key {
            "icon" => self.set_icon(None, base.form.icon_url, cx),
            LIBRARY_KEY => self.set_library(bool_of(&base.form.values, LIBRARY_KEY), cx),
            _ => {
                let value = match (base.form.values.get(key), self.form.values.get(key)) {
                    (Some(v), _) => v.clone(),
                    (None, Some(WireValue::List(_))) => WireValue::List(Vec::new()),
                    (None, Some(WireValue::Bool(_))) => WireValue::Bool(false),
                    (None, _) => WireValue::Text(String::new()),
                };
                self.set_value(key, value, cx);
            }
        }
    }

    /// Drops every change made since the editor opened.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let mut form = self.initial.clone();
        // Keep the schema's zero values so the reset form compares like the loaded one.
        for (key, value) in &self.form.values {
            form.values.entry(key.clone()).or_insert_with(|| match value {
                WireValue::List(_) => WireValue::List(Vec::new()),
                WireValue::Bool(_) => WireValue::Bool(false),
                WireValue::Text(_) => WireValue::Text(String::new()),
            });
        }
        self.form = form;
        self.clear_result();
        self.field_errors.clear();
        cx.notify();
    }

    fn tags_field(&self) -> Option<&SchemaField> {
        self.schema.as_ref()?.fields.iter().find(|f| f.key == TAGS_KEY)
    }

    /// Whether the schema offers the Library tag.
    fn has_library_tag(&self) -> bool {
        self.tags_field().is_some_and(|f| f.enum_values.iter().any(|v| v == LIBRARY_TAG))
    }

    fn tags_max(&self) -> Option<usize> {
        self.tags_field().and_then(|f| f.max_items).filter(|&m| m > 0)
    }

    /// Checks or unchecks Library. Checking also selects the Library tag when the tags field has room, unchecking
    /// removes it.
    pub fn set_library(&mut self, on: bool, cx: &mut Context<Self>) {
        self.form.values.insert(LIBRARY_KEY.to_owned(), WireValue::Bool(on));
        self.clear_field_error(LIBRARY_KEY);
        if self.has_library_tag() {
            let tags = library_tags(list_of(&self.form.values, TAGS_KEY), on, self.tags_max());
            if tags != list_of(&self.form.values, TAGS_KEY) {
                self.form.values.insert(TAGS_KEY.to_owned(), WireValue::List(tags));
                self.clear_field_error(TAGS_KEY);
            }
        }
        self.clear_result();
        cx.notify();
    }

    /// Selects the Library tag if there is room for it.
    pub fn add_library_tag(&mut self, cx: &mut Context<Self>) {
        if let LibraryTag::Missing { room: true, .. } = self.library_tag() {
            self.update_value(
                TAGS_KEY,
                |prev| {
                    let mut tags = match prev {
                        Some(WireValue::List(l)) => l.clone(),
                        _ => Vec::new(),
                    };
                    tags.push(LIBRARY_TAG.to_owned());
                    WireValue::List(tags)
                },
                cx,
            );
        }
    }

    pub fn library_tag(&self) -> LibraryTag {
        if !bool_of(&self.form.values, LIBRARY_KEY) || !self.has_library_tag() {
            return LibraryTag::Fine;
        }
        let tags = list_of(&self.form.values, TAGS_KEY);
        if tags.iter().any(|t| t == LIBRARY_TAG) {
            return LibraryTag::Fine;
        }
        let max = self.tags_max().unwrap_or(usize::MAX);
        LibraryTag::Missing { room: tags.len() < max, max }
    }

    /// Required schema fields that have a value, and how many there are.
    pub fn required_progress(&self) -> (usize, usize) {
        let Some(schema) = &self.schema else { return (0, 0) };
        let required: Vec<&SchemaField> = schema.fields.iter().filter(|f| f.required).collect();
        let filled = required.iter().filter(|f| !is_blank(self.form.values.get(&f.key))).count();
        (filled, required.len())
    }

    /// The message to show after a failed attempt, `None` when nothing failed.
    pub fn fail_copy(&self) -> Option<String> {
        if self.has_field_errors() {
            Some("Fix the highlighted fields.".into())
        } else if let Some(e) = &self.publish_error {
            Some(e.clone())
        } else if self.validation_error {
            Some("Couldn't validate this addon.".into())
        } else {
            None
        }
    }

    fn clear_result(&mut self) {
        self.validated = false;
        self.validation_error = false;
        self.publish_error = None;
    }

    fn clear_field_error(&mut self, key: &str) {
        self.field_errors.remove(key);
    }

    /// Sets a field's value, then clears the validation result and that field's error.
    pub fn set_value(&mut self, key: &str, value: WireValue, cx: &mut Context<Self>) {
        if self.form.values.get(key) != Some(&value) {
            self.form.values.insert(key.to_owned(), value);
        }
        self.clear_result();
        self.clear_field_error(key);
        cx.notify();
    }

    /// Like [`Self::set_value`], with the new value computed from the current one.
    pub fn update_value(&mut self, key: &str, f: impl FnOnce(Option<&WireValue>) -> WireValue, cx: &mut Context<Self>) {
        let next = f(self.form.values.get(key));
        self.set_value(key, next, cx);
    }

    /// Sets the icon asset id and preview URL. Both changes clear the validation result and the icon error.
    pub fn set_icon(&mut self, asset_id: Option<String>, url: Option<String>, cx: &mut Context<Self>) {
        self.form.icon_asset_id = asset_id;
        self.clear_result();
        self.clear_field_error("icon");
        self.form.icon_url = url;
        self.clear_result();
        self.clear_field_error("icon");
        cx.notify();
    }

    fn apply_invalid_result(&mut self, fields: FieldErrors, cx: &mut Context<Self>) {
        if let Some(first) = first_error_key(&fields) {
            self.field_errors = fields;
            cx.emit(FormEvent::ScrollToError(first));
            return;
        }
        self.validation_error = true;
    }

    fn mark_not_open(&mut self) {
        self.editable = false;
        self.submission_id = None;
        self.publish_error = Some("This submission is no longer open.".into());
    }

    fn resume(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        // Values can't be read without the schema.
        let Some(schema) = self.schema.clone() else {
            self.publish_error = Some(developer::VALUES.message(&ApiError::NotFound));
            cx.notify();
            return;
        };
        self.resuming = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = run_blocking(cx, move || developer::values(&EditorSource::Submission { id }, &schema)).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Err(e) => this.publish_error = Some(developer::VALUES.message(&e)),
                    Ok(SourceValues { kind, values }) => {
                        this.submission_id = Some(id);
                        this.form = values_to_form(&values);
                        this.clear_result();
                        this.field_errors.clear();
                        this.editable = true;
                        cx.emit(FormEvent::Resumed(kind));
                    }
                }
                this.resuming = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn validate(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.validating = true;
        self.publish_error = None;
        self.field_errors.clear();
        self.validation_error = false;
        cx.notify();
        let form = self.form.clone();
        let submission_id = self.submission_id;
        cx.spawn(async move |this, cx| {
            let result = run_blocking(cx, move || developer::validate_addon(form, submission_id)).await;
            let _ = this.update(cx, |this, cx| {
                let mut passed = false;
                match result {
                    ValidateResult::NotOpen(_) => this.mark_not_open(),
                    ValidateResult::AlreadyOpen(id) => this.already_open_id = Some(id),
                    ValidateResult::Failed(_) => this.validation_error = true,
                    ValidateResult::Valid => passed = true,
                    ValidateResult::Invalid { fields, .. } => this.apply_invalid_result(fields, cx),
                }
                this.validated = passed;
                this.validating = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy() || !self.validated {
            return;
        }
        self.submitting = true;
        self.publish_error = None;
        self.field_errors.clear();
        cx.notify();
        let form = self.form.clone();
        let submission_id = self.submission_id;
        cx.spawn(async move |this, cx| {
            let result = run_blocking(cx, move || developer::submit_addon(form, submission_id)).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    SubmitAddonResult::Submitted(_) => {
                        let created = this.submission_id.is_none();
                        let (title, description) = if created {
                            ("Addon submitted", "It's now in review.")
                        } else {
                            ("Submission updated", "Your changes were saved.")
                        };
                        toast::show(cx, toast::Toast::new(title, description).icon(icons::CHECK));
                        cx.emit(FormEvent::Submitted);
                    }
                    SubmitAddonResult::AlreadyOpen(id) => this.already_open_id = Some(id),
                    SubmitAddonResult::Invalid { fields, .. } => {
                        this.validated = false;
                        this.apply_invalid_result(fields, cx);
                    }
                    SubmitAddonResult::NotOpen(_) => this.mark_not_open(),
                    SubmitAddonResult::Error(message) => this.publish_error = Some(message),
                }
                this.submitting = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Validates first, then submits once the declaration has passed validation.
    pub fn primary_action(&mut self, cx: &mut Context<Self>) {
        if self.validated {
            self.submit(cx);
        } else {
            self.validate(cx);
        }
    }

    pub fn dismiss_already_open(&mut self, cx: &mut Context<Self>) {
        self.already_open_id = None;
        cx.notify();
    }

    pub fn resume_already_open(&mut self, cx: &mut Context<Self>) {
        let id = self.already_open_id.take();
        cx.notify();
        if let Some(id) = id {
            self.resume(id, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_error_follows_form_order() {
        let mut errors = FieldErrors::new();
        errors.insert("kofi".into(), vec!["x".into()]);
        errors.insert("repo".into(), vec!["y".into()]);
        errors.insert("empty".into(), vec![]);
        assert_eq!(first_error_key(&errors), Some("repo"));
        assert_eq!(first_error_key(&FieldErrors::new()), None);
        errors.insert("icon".into(), vec!["z".into()]);
        assert_eq!(first_error_key(&errors), Some("icon"));
    }

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn checking_library_adds_the_tag_only_when_there_is_room() {
        assert_eq!(library_tags(tags(&["UI"]), true, Some(3)), tags(&["UI", "Library"]));
        assert_eq!(library_tags(tags(&["UI", "Raid", "Map"]), true, Some(3)), tags(&["UI", "Raid", "Map"]));
        assert_eq!(library_tags(tags(&["UI", "Raid", "Map"]), true, None), tags(&["UI", "Raid", "Map", "Library"]));
        assert_eq!(library_tags(tags(&["Library", "UI"]), true, Some(3)), tags(&["Library", "UI"]));
    }

    #[test]
    fn unchecking_library_removes_the_tag_even_when_picked_by_hand() {
        assert_eq!(library_tags(tags(&["UI", "Library"]), false, Some(3)), tags(&["UI"]));
        assert_eq!(library_tags(tags(&["UI"]), false, Some(3)), tags(&["UI"]));
    }

    #[test]
    fn blank_values() {
        assert!(is_blank(None));
        assert!(is_blank(Some(&WireValue::Text("  ".into()))));
        assert!(is_blank(Some(&WireValue::List(vec![]))));
        assert!(is_blank(Some(&WireValue::Bool(false))));
        assert!(!is_blank(Some(&WireValue::Text("x".into()))));
    }
}
