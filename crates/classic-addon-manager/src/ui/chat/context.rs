//! Page-aware context for the Daru companion rail: reads the active page's live state (selected Dashboard addon,
//! Addon Browser tag/search filter, Troubleshooting log diagnostics) to power the dismissible context chip,
//! context-aware starter prompts, and concise prompt prefixes sent to the backend.
use cam_core::addon;
use cam_core::api::AddonManifest;
use cam_ui::icons::{self, Lucide};
use gpui_kit::{App, AppContext as _, Context, Entity, Global};

use crate::{
    state,
    ui::pages::{PageId, addons, dashboard},
};

/// One-click starter prompt shown in Daru's empty state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StarterPrompt {
    pub category: &'static str,
    pub prompt: String,
}

/// One diagnostic issue captured by the Troubleshooting page, shared with Daru.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticIssueSummary {
    pub addon: String,
    pub error: String,
    pub file: String,
    pub count: i64,
}

/// Latest diagnostics scan published by `TroubleshootingPage`.
#[derive(Default)]
pub struct DiagnosticsContext {
    pub scanned: bool,
    pub issues: Vec<DiagnosticIssueSummary>,
}

struct DiagnosticsGlobal(Entity<DiagnosticsContext>);
impl Global for DiagnosticsGlobal {}

/// The shared diagnostics summary observed by the Daru companion rail.
pub fn diagnostics_context(cx: &mut App) -> Entity<DiagnosticsContext> {
    if let Some(g) = cx.try_global::<DiagnosticsGlobal>() {
        return g.0.clone();
    }
    let entity = cx.new(|_| DiagnosticsContext::default());
    cx.set_global(DiagnosticsGlobal(entity.clone()));
    entity
}

impl DiagnosticsContext {
    pub fn set_issues(&mut self, issues: Vec<DiagnosticIssueSummary>, cx: &mut Context<Self>) {
        self.scanned = true;
        self.issues = issues;
        cx.notify();
    }
}

/// Active context snapshot for Daru's chip, starters, and prompt prefix.
#[derive(Clone, Debug)]
pub struct ChatContext {
    /// Stable identity for detach tracking: detaching `dashboard:Accountant` stays detached until selection or page
    /// changes.
    pub key: String,
    /// Short label shown inside the composer context chip.
    pub chip_label: String,
    /// Secondary muted detail inside the chip (e.g. `"v2.3.0"` or `"Economy"`).
    pub chip_detail: Option<String>,
    /// Concise header prepended to the prompt sent to `/ai/chat/stream` when attached.
    pub prompt_prefix: String,
    /// Subtitle shown in the empty state header.
    pub subtitle: String,
    /// Hint shown at the bottom of the empty state.
    pub empty_hint: String,
    /// 3 contextual starter prompts.
    pub starters: Vec<StarterPrompt>,
    pub icon: Lucide,
}

impl ChatContext {
    /// Explicit context for a catalog addon inspected in `RemoteAddonDialog` on the Addon Browser.
    pub fn for_catalog_addon(manifest: &AddonManifest) -> Self {
        let name = manifest.alias.as_str();
        let mut prefix = format!(
            "[Context: User is inspecting catalog addon '{}' (id: {}, by {}) in the Addon Browser",
            manifest.alias, manifest.name, manifest.author
        );
        if !manifest.description.is_empty() {
            prefix.push_str(&format!(". Description: {}", manifest.description));
        }
        if !manifest.dependencies.is_empty() {
            prefix.push_str(&format!(". Dependencies: {}", manifest.dependencies.join(", ")));
        }
        prefix.push(']');

        Self {
            key: format!("catalog-addon:{}", manifest.name),
            chip_label: name.to_string(),
            chip_detail: Some("Catalog".into()),
            prompt_prefix: prefix,
            subtitle: format!("Inspecting {name} in the Addon Browser."),
            empty_hint: "Click any addon in the catalog to explore, or detach the chip to ask anything.".into(),
            starters: vec![
                StarterPrompt {
                    category: "Overview",
                    prompt: format!("What does {name} do and is it worth installing?"),
                },
                StarterPrompt { category: "Setup", prompt: format!("How do I configure {name} after installing it?") },
                StarterPrompt {
                    category: "Compare",
                    prompt: format!("Are there alternatives or companion addons for {name}?"),
                },
            ],
            icon: icons::BLOCKS,
        }
    }

    /// Explicit context for one addon's log errors from the Troubleshooting page.
    pub fn for_diagnostic_addon(addon_name: &str, issues: &[DiagnosticIssueSummary]) -> Self {
        let display = if addon_name == "x2ui" { "Addon API" } else { addon_name };
        let summary_lines: Vec<String> =
            issues.iter().take(3).map(|i| format!("{} (in {}, x{})", i.error, i.file, i.count)).collect();
        let prefix = format!(
            "[Context: Troubleshooting addon '{}' from ArcheAge.log. Detected errors: {}]",
            display,
            summary_lines.join("; ")
        );
        Self {
            key: format!("diag:{addon_name}"),
            chip_label: display.to_string(),
            chip_detail: Some(format!("{} {}", issues.len(), if issues.len() == 1 { "error" } else { "errors" })),
            prompt_prefix: prefix,
            subtitle: format!("Diagnosing log errors for {display}."),
            empty_hint: "Daru can explain Lua errors, check addon READMEs, or suggest fixes.".into(),
            starters: vec![
                StarterPrompt {
                    category: "Diagnose",
                    prompt: format!("Explain these {display} log errors and how I can fix them."),
                },
                StarterPrompt {
                    category: "Updates",
                    prompt: format!("Is there a newer release of {display} that fixes this?"),
                },
                StarterPrompt {
                    category: "Recovery",
                    prompt: "When should I reset addon_settings vs. reinstalling an addon?".into(),
                },
            ],
            icon: icons::TRIANGLE_ALERT,
        }
    }
}

/// Resolves the live context for `active_page` from the app's stores.
pub fn resolve_page_context(active_page: PageId, cx: &mut App) -> ChatContext {
    match active_page {
        PageId::Dashboard => resolve_dashboard(cx),
        PageId::Addons => resolve_addons(cx),
        PageId::Troubleshooting => resolve_troubleshooting(cx),
        PageId::Developer => ChatContext {
            key: "page:developer".into(),
            chip_label: "Developer".into(),
            chip_detail: None,
            prompt_prefix:
                "[Context: User is on the Developer page managing or publishing addons in Classic Addon Manager]".into(),
            subtitle: "Help with addon packaging, releases, and catalog rules.".into(),
            empty_hint: "Ask about manifest fields, versioning, or how Classic Addon Manager indexes releases.".into(),
            starters: vec![
                StarterPrompt {
                    category: "Publish",
                    prompt: "How do I prepare a GitHub repo for the addon catalog?".into(),
                },
                StarterPrompt {
                    category: "Releases",
                    prompt: "How does Classic Addon Manager detect new addon releases?".into(),
                },
                StarterPrompt {
                    category: "Docs",
                    prompt: "Where does the manager store installed addons and metadata?".into(),
                },
            ],
            icon: icons::CODE_XML,
        },
        PageId::Settings => ChatContext {
            key: "page:settings".into(),
            chip_label: "Settings".into(),
            chip_detail: None,
            prompt_prefix: "[Context: User is on the Settings page of Classic Addon Manager]".into(),
            subtitle: "Questions about paths, updates, or ArcheAge Classic.".into(),
            empty_hint: "Ask about Classic Addon Manager settings, addons, or the ArcheAge Classic wiki.".into(),
            starters: vec![
                StarterPrompt {
                    category: "Paths",
                    prompt: "Where should my ArcheAge Classic folder path point?".into(),
                },
                StarterPrompt { category: "Updates", prompt: "How do automatic update checks work?".into() },
                StarterPrompt {
                    category: "Wiki",
                    prompt: "Search the ArcheAge Classic wiki for daily reset times".into(),
                },
            ],
            icon: icons::SETTINGS_2,
        },
    }
}

fn resolve_dashboard(cx: &mut App) -> ChatContext {
    let selected = dashboard::model(cx).read(cx).selected.clone();
    let addons_store = state::addons(cx).read(cx);
    let installed_count = addons_store.installed_addons.len();
    let updates_count = addons_store.updates_available_count;

    if let Some(sel) = selected {
        let latest = addons_store.latest_releases.get(&sel.name);
        let has_update = latest.is_some_and(|r| addon::has_update(&sel, r));
        let latest_tag = latest.map(|r| r.tag_name.clone());
        let display = if sel.alias.is_empty() { sel.name.clone() } else { sel.alias.clone() };
        let version_label = if !sel.is_managed {
            "Manual".to_string()
        } else if !sel.version.is_empty() {
            sel.version.clone()
        } else {
            "Installed".to_string()
        };

        let mut prefix = format!(
            "[Context: User is on Dashboard viewing installed addon '{}' (id: {}, version: {}, managed: {})",
            display, sel.name, version_label, sel.is_managed
        );
        if has_update && let Some(tag) = &latest_tag {
            prefix.push_str(&format!(", update available: {tag}"));
        }
        prefix.push(']');

        let first_starter = if has_update && let Some(tag) = &latest_tag {
            StarterPrompt { category: "Update", prompt: format!("What changed in {display} {tag}?") }
        } else if !sel.is_managed {
            StarterPrompt {
                category: "Manual",
                prompt: format!("How do I manage or troubleshoot the manual addon {display}?"),
            }
        } else {
            StarterPrompt { category: "Guide", prompt: format!("How do I get the most out of {display}?") }
        };

        return ChatContext {
            key: format!("dashboard:{}", sel.name),
            chip_label: display.clone(),
            chip_detail: Some(version_label),
            prompt_prefix: prefix,
            subtitle: format!("Context synced with {display} on your Dashboard."),
            empty_hint: "Select another addon on the left to switch Daru's context automatically.".into(),
            starters: vec![
                first_starter,
                StarterPrompt {
                    category: "Troubleshoot",
                    prompt: format!("Are there any known issues or setup tips for {display}?"),
                },
                StarterPrompt { category: "Discover", prompt: format!("Which addons pair well with {display}?") },
            ],
            icon: icons::PACKAGE,
        };
    }

    let detail = if updates_count > 0 {
        Some(format!("{updates_count} {}", if updates_count == 1 { "update" } else { "updates" }))
    } else if installed_count > 0 {
        Some(format!("{installed_count} installed"))
    } else {
        None
    };

    ChatContext {
        key: "dashboard:overview".into(),
        chip_label: "Dashboard".into(),
        chip_detail: detail,
        prompt_prefix: format!(
            "[Context: User is on Dashboard with {installed_count} installed addons ({updates_count} updates available)]"
        ),
        subtitle: "Ask about your installed addons, updates, or ArcheAge Classic.".into(),
        empty_hint: "Select any installed addon on the left to attach it as context.".into(),
        starters: vec![
            StarterPrompt {
                category: "Discover",
                prompt: "What are the best starter addons for ArcheAge Classic?".into(),
            },
            StarterPrompt { category: "Manager", prompt: "How do I install a ZIP addon safely?".into() },
            StarterPrompt {
                category: "Wiki",
                prompt: "Search the ArcheAge Classic wiki for daily event timers".into(),
            },
        ],
        icon: icons::HOUSE,
    }
}

fn resolve_addons(cx: &mut App) -> ChatContext {
    let catalog = addons::catalog(cx);
    let (tag, query, total) = {
        let c = catalog.read(cx);
        (c.selected_tag().to_string(), c.search_query().trim().to_string(), c.addons.len())
    };
    let has_tag = !tag.is_empty() && tag != addons::ALL_TAG;
    let has_query = !query.is_empty();

    let (key, detail, prefix, subtitle, first_starter) = if has_query {
        (
            format!("addons:query:{query}"),
            Some(format!("\"{query}\"")),
            format!("[Context: User is searching the Addon Browser catalog ({total} addons) for '{query}']"),
            format!("Searching the catalog for \"{query}\"."),
            StarterPrompt {
                category: "Compare",
                prompt: format!("Which catalog addons best match \"{query}\" and how do they compare?"),
            },
        )
    } else if has_tag {
        (
            format!("addons:tag:{tag}"),
            Some(tag.clone()),
            format!(
                "[Context: User is browsing the '{tag}' category in the Addon Browser ({total} total catalog addons)]"
            ),
            format!("Browsing {tag} addons in the catalog."),
            StarterPrompt {
                category: "Recommend",
                prompt: format!("Which {tag} addons from the catalog do you recommend most?"),
            },
        )
    } else {
        (
            "addons:all".into(),
            (total > 0).then(|| format!("{total} addons")),
            format!("[Context: User is browsing the Addon Browser catalog ({total} addons available)]"),
            "Find, compare, and inspect addons from the catalog.".into(),
            StarterPrompt {
                category: "Recommend",
                prompt: "Recommend essential UI and quality-of-life addons from the catalog".into(),
            },
        )
    };

    ChatContext {
        key,
        chip_label: "Addon Browser".into(),
        chip_detail: detail,
        prompt_prefix: prefix,
        subtitle,
        empty_hint: "Filter by tag or open any addon card while keeping Daru open beside you.".into(),
        starters: vec![
            first_starter,
            StarterPrompt {
                category: "Economy",
                prompt: "What are the best addons for trade packs, timers, or gold tracking?".into(),
            },
            StarterPrompt {
                category: "Setup",
                prompt: "How does Classic Addon Manager handle library dependencies?".into(),
            },
        ],
        icon: icons::BLOCKS,
    }
}

fn resolve_troubleshooting(cx: &mut App) -> ChatContext {
    let diag = diagnostics_context(cx);
    let (scanned, issues) = {
        let d = diag.read(cx);
        (d.scanned, d.issues.clone())
    };

    if scanned && !issues.is_empty() {
        let count = issues.len();
        let mut addon_names: Vec<String> = Vec::new();
        for issue in &issues {
            let name = if issue.addon == "x2ui" { "Addon API".to_string() } else { issue.addon.clone() };
            if !addon_names.contains(&name) {
                addon_names.push(name);
            }
        }
        let sample_errors: Vec<String> =
            issues.iter().take(4).map(|i| format!("{}: {} ({})", i.addon, i.error, i.file)).collect();
        let prefix = format!(
            "[Context: User is on the Troubleshooting page. Diagnostics found {count} log issues across {}: {}]",
            addon_names.join(", "),
            sample_errors.join(" | ")
        );
        let first_addon = addon_names[0].clone();
        return ChatContext {
            key: format!("troubleshooting:{count}:{}", addon_names.join(",")),
            chip_label: "Log Diagnostics".into(),
            chip_detail: Some(format!("{count} {}", if count == 1 { "issue" } else { "issues" })),
            prompt_prefix: prefix,
            subtitle: format!(
                "Found {count} {} across {}.",
                if count == 1 { "issue" } else { "issues" },
                addon_names.join(", ")
            ),
            empty_hint: "Expand any failing addon on the left and click \"Ask Daru\" to send its exact error.".into(),
            starters: vec![
                StarterPrompt {
                    category: "Diagnose",
                    prompt: format!("What's causing the {first_addon} errors in my addon log, and how do I fix them?"),
                },
                StarterPrompt {
                    category: "Priority",
                    prompt: "Which of my detected addon log errors are serious vs. harmless?".into(),
                },
                StarterPrompt {
                    category: "Recovery",
                    prompt: "Will resetting addon_settings fix these errors without losing my addons?".into(),
                },
            ],
            icon: icons::TRIANGLE_ALERT,
        };
    }

    ChatContext {
        key: "troubleshooting:clean".into(),
        chip_label: "Troubleshooting".into(),
        chip_detail: scanned.then(|| "No log errors".into()),
        prompt_prefix: "[Context: User is on the Troubleshooting page (addon log scan shows no errors)]".into(),
        subtitle: "Help diagnosing addon crashes, missing UI, or load order.".into(),
        empty_hint: "Describe what isn't working in-game and Daru will walk through the fix.".into(),
        starters: vec![
            StarterPrompt {
                category: "Not loading",
                prompt: "My addon is installed in the manager but doesn't appear in-game — how do I fix it?".into(),
            },
            StarterPrompt {
                category: "Reset",
                prompt: "When should I use Reset addon settings vs. reinstalling?".into(),
            },
            StarterPrompt {
                category: "Logs",
                prompt: "How does Classic Addon Manager read ArcheAge.log for addon errors?".into(),
            },
        ],
        icon: icons::WRENCH,
    }
}

/// Where a prompt originated, used to phrase the language hint sent to Daru.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptSource {
    /// Typed directly by the user: reply in the language of their message, falling back to OS language if ambiguous.
    Typed,
    /// Triggered from a built-in English UI button (starter card or Troubleshooting diagnostic action): reply in the
    /// user's OS language.
    UiPreset,
}

/// Combines the user's message with an optional attached page context prefix and a lightweight OS language hint before
/// sending to the SSE endpoint.
pub fn compose_prompt(
    user_message: &str,
    context_prefix: Option<&str>,
    ui_language: Option<&str>,
    source: PromptSource,
) -> String {
    let trimmed = user_message.trim();
    let context = context_prefix.map(str::trim).filter(|p| !p.is_empty());
    let lang = ui_language.map(str::trim).filter(|l| !l.is_empty());

    let lang_line = match (lang, source) {
        (Some(lang), PromptSource::Typed) => Some(format!(
            "[Language: User UI language is {lang}. Reply in the language of the user's message; fall back to {lang} if ambiguous.]"
        )),
        (Some(lang), PromptSource::UiPreset) => Some(format!(
            "[Language: User UI language is {lang}. This prompt came from an English UI button; reply in {lang}.]"
        )),
        (None, PromptSource::Typed) if context.is_some() => {
            Some("[Language: Reply in the language of the user's message.]".to_string())
        }
        _ => None,
    };

    match (context, lang_line) {
        (Some(ctx), Some(lang)) => format!("{ctx}\n{lang}\n\n{trimmed}"),
        (Some(ctx), None) => format!("{ctx}\n\n{trimmed}"),
        (None, Some(lang)) => format!("{lang}\n\n{trimmed}"),
        (None, None) => trimmed.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_prompt_typed_and_preset_language_hints() {
        assert_eq!(compose_prompt("  Why? ", None, None, PromptSource::Typed), "Why?");
        assert_eq!(
            compose_prompt("Why?", Some("[Context: Accountant]"), None, PromptSource::Typed),
            "[Context: Accountant]\n[Language: Reply in the language of the user's message.]\n\nWhy?"
        );
        // Detached context chip still keeps the lightweight language hint.
        assert_eq!(
            compose_prompt("Accountant v2.3.1?", None, Some("de-DE"), PromptSource::Typed),
            "[Language: User UI language is de-DE. Reply in the language of the user's message; fall back to de-DE if ambiguous.]\n\nAccountant v2.3.1?"
        );
        // Built-in English starter / diagnostic buttons instruct Daru to follow OS language.
        assert_eq!(
            compose_prompt(
                "What changed in Accountant v2.3.1?",
                Some("[Context: Accountant]"),
                Some("nb-NO"),
                PromptSource::UiPreset,
            ),
            "[Context: Accountant]\n[Language: User UI language is nb-NO. This prompt came from an English UI button; reply in nb-NO.]\n\nWhat changed in Accountant v2.3.1?"
        );
    }
}
