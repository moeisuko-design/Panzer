use std::collections::{HashMap, HashSet};

use crate::models::{ModuleId, ModuleUsage};

/// Implemented by each heavy module runtime so the shell can deterministically
/// drop caches, WebViews, CRDT docs, or P2P connections when no window uses it.
pub trait ModuleLifecycle: Send {
    fn module_id(&self) -> ModuleId;
    fn on_activate(&mut self) {}
    fn on_release(&mut self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleTransition {
    /// Set if a module transitioned from 0 active windows to 1.
    pub activated: Option<ModuleId>,
    /// Set if a previously active module dropped to 0 active windows and should release RAM.
    pub released: Option<ModuleId>,
}

/// Tracks which window labels currently hold each module so pop-out windows and
/// the main window can share or release module runtimes safely.
#[derive(Debug, Default)]
pub struct ModuleRegistry {
    window_to_module: HashMap<String, ModuleId>,
    module_windows: HashMap<ModuleId, HashSet<String>>,
}

impl ModuleRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_window_module(
        &mut self,
        window_label: impl Into<String>,
        next_module: ModuleId,
    ) -> ModuleTransition {
        let label = window_label.into();

        if self.window_to_module.get(&label).copied() == Some(next_module) {
            return ModuleTransition {
                activated: None,
                released: None,
            };
        }

        let released = self.detach_window(&label);

        let activated = if next_module == ModuleId::Dashboard {
            None
        } else {
            let entry = self.module_windows.entry(next_module).or_default();
            let was_empty = entry.is_empty();
            entry.insert(label.clone());
            was_empty.then_some(next_module)
        };

        self.window_to_module.insert(label, next_module);

        ModuleTransition {
            activated,
            released,
        }
    }

    /// Removes a closed window and returns the module to release if its refcount reached 0.
    pub fn unregister_window(&mut self, window_label: &str) -> Option<ModuleId> {
        self.detach_window(window_label)
    }

    pub fn active_module_for(&self, window_label: &str) -> ModuleId {
        self.window_to_module
            .get(window_label)
            .copied()
            .unwrap_or(ModuleId::Dashboard)
    }

    pub fn usage_summary(&self) -> Vec<ModuleUsage> {
        let mut usage: Vec<ModuleUsage> = self
            .module_windows
            .iter()
            .filter(|(_, windows)| !windows.is_empty())
            .map(|(&module, windows)| ModuleUsage {
                module,
                window_count: windows.len(),
            })
            .collect();
        usage.sort_by_key(|item| item.module.as_str());
        usage
    }

    fn detach_window(&mut self, window_label: &str) -> Option<ModuleId> {
        let prev = self.window_to_module.remove(window_label)?;
        if prev == ModuleId::Dashboard {
            return None;
        }

        if let Some(windows) = self.module_windows.get_mut(&prev) {
            windows.remove(window_label);
            if windows.is_empty() {
                self.module_windows.remove(&prev);
                return Some(prev);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_modules_in_single_window_activates_and_releases() {
        let mut reg = ModuleRegistry::new();

        let t1 = reg.set_window_module("main", ModuleId::Chess);
        assert_eq!(t1.activated, Some(ModuleId::Chess));
        assert_eq!(t1.released, None);

        let t2 = reg.set_window_module("main", ModuleId::Browser);
        assert_eq!(t2.activated, Some(ModuleId::Browser));
        assert_eq!(t2.released, Some(ModuleId::Chess));

        let t3 = reg.set_window_module("main", ModuleId::Dashboard);
        assert_eq!(t3.activated, None);
        assert_eq!(t3.released, Some(ModuleId::Browser));
        assert!(reg.usage_summary().is_empty());
    }

    #[test]
    fn popout_window_keeps_module_alive_until_last_window_closes() {
        let mut reg = ModuleRegistry::new();

        assert_eq!(
            reg.set_window_module("main", ModuleId::NoteWork).activated,
            Some(ModuleId::NoteWork)
        );
        // Second window also opens NoteWork -> already active, no duplicate activation
        assert_eq!(
            reg.set_window_module("popout-1", ModuleId::NoteWork)
                .activated,
            None
        );

        // Main window switches to Browser -> NoteWork is still held by popout-1
        let t = reg.set_window_module("main", ModuleId::Browser);
        assert_eq!(t.activated, Some(ModuleId::Browser));
        assert_eq!(t.released, None);

        // Closing popout-1 releases NoteWork
        assert_eq!(reg.unregister_window("popout-1"), Some(ModuleId::NoteWork));
        // Closing main releases Browser
        assert_eq!(reg.unregister_window("main"), Some(ModuleId::Browser));
    }
}
