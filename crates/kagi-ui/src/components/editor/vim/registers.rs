/*!
 * Vim registers: unnamed, `0` (last yank), `1`-`9` (deletes), `-`
 * (small delete), `a`-`z` (`A`-`Z` append), `_` (black hole) and `+`/`*`
 * (the system clipboard, read and written through the host).
 */

use std::collections::HashMap;

use super::Host;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterKind {
    Char,
    Line,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Register {
    pub text: String,
    pub kind: RegisterKind,
}

#[derive(Default)]
pub struct Registers {
    /// Like Neovim's `clipboard=unnamedplus`: the unnamed register is the system clipboard.
    pub clipboard: bool,
    unnamed: Option<Register>,
    /**
     * A command runs at one of several cursors: yanks also go to `local`, so each
     * cursor pastes what it yanked.
     */
    pub per_cursor: bool,
    pub local: Option<Register>,
    named: HashMap<char, Register>,
    numbered: Vec<Register>,
}

impl Registers {
    /// Stores yanked (`deleted == false`) or deleted text.
    pub fn store(
        &mut self,
        name: Option<char>,
        register: Register,
        deleted: bool,
        host: &mut dyn Host,
    ) {
        match name {
            Some('_') => return,
            Some('+' | '*') => host.clipboard_write(register.text.clone()),
            Some(c @ 'A'..='Z') => {
                let lower = c.to_ascii_lowercase();
                let entry = self.named.entry(lower).or_insert_with(|| Register {
                    text: String::new(),
                    kind: register.kind,
                });
                if register.kind == RegisterKind::Line
                    && !entry.text.ends_with('\n')
                    && !entry.text.is_empty()
                {
                    entry.text.push('\n');
                    entry.kind = RegisterKind::Line;
                }
                entry.text.push_str(&register.text);
                self.unnamed = Some(entry.clone());
                return;
            }
            Some(c @ 'a'..='z') => {
                self.named.insert(c, register.clone());
            }
            _ => {
                if self.clipboard {
                    host.clipboard_write(register.text.clone());
                }
                if deleted {
                    if register.kind == RegisterKind::Line || register.text.contains('\n') {
                        self.numbered.insert(0, register.clone());
                        self.numbered.truncate(9);
                    } else {
                        self.named.insert('-', register.clone());
                    }
                } else {
                    self.named.insert('0', register.clone());
                }
                if self.per_cursor {
                    self.local = Some(register.clone());
                }
            }
        }
        self.unnamed = Some(register);
    }

    pub fn get(&self, name: Option<char>, host: &mut dyn Host) -> Option<Register> {
        if matches!(name, None | Some('"'))
            && self.per_cursor
            && let Some(local) = &self.local
        {
            // Unless something else was copied since.
            let copied_elsewhere = self.clipboard
                && host
                    .clipboard_read()
                    .is_some_and(|text| self.unnamed.as_ref().is_none_or(|r| r.text != text));
            if !copied_elsewhere {
                return Some(local.clone());
            }
        }
        match name {
            /*
             * With the clipboard on, text copied elsewhere wins; our own
             * yank keeps its kind (linewise, blockwise).
             */
            None | Some('"') if self.clipboard => match host.clipboard_read() {
                Some(text) if self.unnamed.as_ref().is_none_or(|r| r.text != text) => {
                    let kind = if text.ends_with('\n') {
                        RegisterKind::Line
                    } else {
                        RegisterKind::Char
                    };
                    Some(Register { text, kind })
                }
                _ => self.unnamed.clone(),
            },
            None | Some('"') => self.unnamed.clone(),
            Some('+' | '*') => {
                let text = host.clipboard_read()?;
                let kind = if text.ends_with('\n') {
                    RegisterKind::Line
                } else {
                    RegisterKind::Char
                };
                Some(Register { text, kind })
            }
            Some(c @ '1'..='9') => self.numbered.get(c as usize - '1' as usize).cloned(),
            Some(c) => self.named.get(&c.to_ascii_lowercase()).cloned(),
        }
    }

    /// Sets a read-only register (`/` last search, `:` last command, `.` last insert).
    pub fn set_special(&mut self, name: char, text: String) {
        self.named.insert(
            name,
            Register {
                text,
                kind: RegisterKind::Char,
            },
        );
    }
}
