//! Keyboard routing: global shortcuts, per-screen navigation and form editing.
#![forbid(unsafe_code)]

use super::*;
use crate::input::FormEvent;

impl App {
    fn recent_count(&self) -> usize {
        self.summary
            .as_ref()
            .map(|summary| summary.history.len().min(5))
            .unwrap_or(0)
    }

    /// Feed one terminal key through the state machine. All effects (screen
    /// changes, form edits, status updates) happen here; this method never
    /// touches a terminal.
    pub fn on_key(&mut self, key: Key) {
        if matches!(&key, Key::CtrlC) {
            self.quit = true;
            return;
        }
        if self.screen.is_main() && (self.mgr.expire_if_idle() || !self.mgr.is_unlocked()) {
            self.enter_locked(true);
            return;
        }
        match self.screen {
            Screen::Onboarding => self.on_onboarding_key(&key),
            Screen::Locked => self.on_locked_key(&key),
            _ => self.on_main_key(&key),
        }
    }

    // ------------------------------------------------------------------
    // Main screens
    // ------------------------------------------------------------------

    fn on_main_key(&mut self, key: &Key) {
        match self.screen {
            Screen::Send => {
                if self.send.stage != SendStage::Form {
                    self.on_send_confirm_key(key);
                    return;
                }
                if self.send.picker_open {
                    self.on_send_picker_key(key);
                    return;
                }
                if self.send.editing {
                    self.on_send_form_key(key);
                    return;
                }
            }
            Screen::Receive => {
                if self.receive.editing_amount {
                    self.on_receive_amount_key(key);
                    return;
                }
            }
            Screen::Contacts => {
                if self.contacts.mode != ContactsMode::View {
                    self.on_contacts_modal_key(key);
                    return;
                }
            }
            Screen::Settings if self.settings.mode != SettingsMode::View => {
                self.on_settings_modal_key(key);
                return;
            }
            _ => {}
        }
        let handled = match self.screen {
            Screen::Dashboard => self.on_dashboard_key(key),
            Screen::Send => self.on_send_key(key),
            Screen::Receive => self.on_receive_key(key),
            Screen::History => self.on_history_key(key),
            Screen::Subaddresses => self.on_subaddress_key(key),
            Screen::Contacts => self.on_contacts_key(key),
            Screen::Settings => self.on_settings_key(key),
            Screen::Help => self.on_help_key(key),
            _ => false,
        };
        if !handled {
            self.on_global_key(key);
        }
    }

    fn on_global_key(&mut self, key: &Key) -> bool {
        match key {
            Key::Tab => {
                self.next_screen(1);
                true
            }
            Key::BackTab => {
                self.next_screen(-1);
                true
            }
            Key::Char(ch) if ('1'..='8').contains(ch) => {
                let index = (*ch as u32 - '1' as u32) as usize;
                if let Some(screen) = Screen::from_index(index) {
                    self.go_to(screen);
                }
                true
            }
            Key::Char('r') | Key::Char('R') => {
                self.request_sync();
                true
            }
            Key::Char('l') | Key::Char('L') => {
                self.lock_now();
                true
            }
            Key::Char('?') => {
                self.go_to(Screen::Help);
                true
            }
            Key::Char('q') | Key::Char('Q') => {
                self.quit = true;
                true
            }
            Key::Escape => {
                if self.screen != Screen::Dashboard {
                    self.go_to(Screen::Dashboard);
                }
                true
            }
            _ => false,
        }
    }

    fn on_dashboard_key(&mut self, key: &Key) -> bool {
        match key {
            Key::ArrowUp => {
                self.dashboard.recent_selected = self.dashboard.recent_selected.saturating_sub(1);
                true
            }
            Key::ArrowDown => {
                let max = self.recent_count().saturating_sub(1);
                self.dashboard.recent_selected = (self.dashboard.recent_selected + 1).min(max);
                true
            }
            Key::Home => {
                self.dashboard.recent_selected = 0;
                true
            }
            Key::End => {
                self.dashboard.recent_selected = self.recent_count().saturating_sub(1);
                true
            }
            Key::Enter => {
                self.go_to(Screen::History);
                true
            }
            _ => false,
        }
    }

    fn on_history_key(&mut self, key: &Key) -> bool {
        let count = self.visible_history().len();
        match key {
            Key::ArrowUp => {
                self.history.selected = self.history.selected.saturating_sub(1);
            }
            Key::ArrowDown => {
                self.history.selected = (self.history.selected + 1).min(count.saturating_sub(1));
            }
            Key::Home => self.history.selected = 0,
            Key::End => self.history.selected = count.saturating_sub(1),
            Key::PageUp => {
                self.history.selected = self.history.selected.saturating_sub(10);
            }
            Key::PageDown => {
                self.history.selected = (self.history.selected + 10).min(count.saturating_sub(1));
            }
            Key::Char('f') | Key::Char('F') => {
                let next = self.history.filter.next();
                self.set_history_filter(next);
                let msg = format!("{}: {}", self.t("history.filter"), self.t(next.label_key()));
                self.set_status(StatusKind::Info, msg);
            }
            _ => return false,
        }
        true
    }

    fn on_subaddress_key(&mut self, key: &Key) -> bool {
        let len = self.subaddresses.items.len();
        match key {
            Key::ArrowUp => {
                self.subaddresses.selected = self.subaddresses.selected.saturating_sub(1);
            }
            Key::ArrowDown => {
                self.subaddresses.selected =
                    (self.subaddresses.selected + 1).min(len.saturating_sub(1));
            }
            Key::Home => self.subaddresses.selected = 0,
            Key::End => self.subaddresses.selected = len.saturating_sub(1),
            Key::Char('n') | Key::Char('N') => {
                let _ = self.new_subaddress();
            }
            _ => return false,
        }
        true
    }

    fn on_receive_key(&mut self, key: &Key) -> bool {
        match key {
            Key::Char('n') | Key::Char('N') => {
                let _ = self.new_subaddress();
                true
            }
            Key::Char('z') | Key::Char('Z') => {
                self.toggle_qr_ascii();
                true
            }
            Key::Enter | Key::Char('a') | Key::Char('A') => {
                self.start_receive_amount_edit();
                true
            }
            _ => false,
        }
    }

    fn start_receive_amount_edit(&mut self) {
        match self.receive.amount_atomic {
            Some(amount) => self
                .receive
                .amount_field
                .set_value(&format_atomic_kst(amount)),
            None => self.receive.amount_field.clear(),
        }
        self.receive.editing_amount = true;
    }

    fn on_receive_amount_key(&mut self, key: &Key) {
        match key {
            Key::Enter => {
                let text = self.receive.amount_field.value().to_string();
                self.apply_receive_amount(&text);
            }
            Key::Escape => {
                self.receive.editing_amount = false;
            }
            Key::Tab | Key::BackTab | Key::ArrowUp | Key::ArrowDown => {}
            other => {
                self.receive.amount_field.handle_key(other);
            }
        }
    }

    fn on_send_key(&mut self, key: &Key) -> bool {
        match key {
            Key::Enter | Key::Char('e') | Key::Char('E') => {
                self.send.editing = true;
                true
            }
            Key::Char('c') | Key::Char('C') => {
                if self.contacts.items.is_empty() {
                    self.refresh_contacts();
                }
                if self.contacts.items.is_empty() {
                    let msg = self.t("contacts.empty");
                    self.set_status(StatusKind::Info, msg);
                } else {
                    self.send.picker_index = self
                        .send
                        .picker_index
                        .min(self.contacts.items.len().saturating_sub(1));
                    self.send.picker_open = true;
                }
                true
            }
            _ => false,
        }
    }

    fn on_send_form_key(&mut self, key: &Key) {
        let was_uri = self.send.form.focus == 3;
        let event = self.send.form.handle_key(key);
        match event {
            FormEvent::Submit => {
                if was_uri {
                    let text = self.send.form.fields[3].value().to_string();
                    if !text.trim().is_empty() {
                        let _ = self.apply_send_uri(&text);
                        return;
                    }
                }
                self.submit_send_form();
            }
            FormEvent::Cancel => {
                self.send.editing = false;
            }
            FormEvent::Changed | FormEvent::FocusChanged | FormEvent::Ignored => {}
        }
    }

    fn on_send_picker_key(&mut self, key: &Key) {
        let len = self.contacts.items.len();
        if len == 0 {
            self.send.picker_open = false;
            return;
        }
        match key {
            Key::ArrowUp => {
                self.send.picker_index = self.send.picker_index.saturating_sub(1);
            }
            Key::ArrowDown => {
                self.send.picker_index = (self.send.picker_index + 1).min(len - 1);
            }
            Key::Enter => {
                if let Some(contact) = self.contacts.items.get(self.send.picker_index).cloned() {
                    self.send.form.fields[0].set_value(&contact.address);
                    self.send.form.set_focus(1);
                    self.send.picker_open = false;
                    self.send.editing = true;
                    self.set_status(StatusKind::Info, "Contact selected");
                }
            }
            Key::Escape => {
                self.send.picker_open = false;
            }
            _ => {}
        }
    }

    fn on_send_confirm_key(&mut self, key: &Key) {
        match self.send.stage {
            SendStage::Confirm => match key {
                Key::Enter => {
                    let phrase = self.send.confirm.value().to_string();
                    if self.confirm_send_phrase(&phrase).is_err() {
                        self.send.confirm.clear();
                    }
                }
                Key::Escape => {
                    self.reset_send_flow(false);
                }
                Key::Tab | Key::BackTab => {}
                other => {
                    self.send.confirm.handle_key(other);
                }
            },
            SendStage::Sent => {
                if matches!(key, Key::Enter | Key::Escape) {
                    self.reset_send_flow(true);
                }
            }
            SendStage::Form => {}
        }
    }

    // ------------------------------------------------------------------
    // Contacts
    // ------------------------------------------------------------------

    fn on_contacts_key(&mut self, key: &Key) -> bool {
        let len = self.contacts.items.len();
        match key {
            Key::ArrowUp => {
                self.contacts.selected = self.contacts.selected.saturating_sub(1);
            }
            Key::ArrowDown => {
                self.contacts.selected = (self.contacts.selected + 1).min(len.saturating_sub(1));
            }
            Key::Home => self.contacts.selected = 0,
            Key::End => self.contacts.selected = len.saturating_sub(1),
            Key::Char('a') | Key::Char('A') => {
                self.contacts.form.clear_all();
                self.contacts.edit_id = None;
                self.contacts.mode = ContactsMode::Form;
            }
            Key::Char('e') | Key::Char('E') | Key::Enter => {
                self.start_contact_edit();
            }
            Key::Char('d') | Key::Char('D') | Key::Del => {
                if let Some(contact) = self.contacts.items.get(self.contacts.selected).cloned() {
                    self.contacts.pending_remove = Some(contact);
                    self.contacts.mode = ContactsMode::ConfirmRemove;
                } else {
                    let msg = self.t("contacts.empty");
                    self.set_status(StatusKind::Info, msg);
                }
            }
            Key::Char('i') | Key::Char('I') => {
                self.contacts.import_field.clear();
                self.contacts.mode = ContactsMode::Import;
            }
            Key::Char('x') | Key::Char('X') => match self.mgr.contacts_export_json() {
                Ok(json) => {
                    self.contacts.export_json = Some(json);
                    self.contacts.mode = ContactsMode::Export;
                }
                Err(err) => self.set_error(err.to_string()),
            },
            _ => return false,
        }
        true
    }

    fn on_contacts_modal_key(&mut self, key: &Key) {
        match self.contacts.mode {
            ContactsMode::Form => {
                let event = self.contacts.form.handle_key(key);
                match event {
                    FormEvent::Submit => self.submit_contact_form(),
                    FormEvent::Cancel => {
                        self.contacts.form.clear_all();
                        self.contacts.edit_id = None;
                        self.contacts.mode = ContactsMode::View;
                    }
                    FormEvent::Changed | FormEvent::FocusChanged | FormEvent::Ignored => {}
                }
            }
            ContactsMode::Import => match key {
                Key::Enter => self.submit_contact_import(),
                Key::Escape => {
                    self.contacts.import_field.clear();
                    self.contacts.mode = ContactsMode::View;
                }
                Key::Tab | Key::BackTab => {}
                other => {
                    self.contacts.import_field.handle_key(other);
                }
            },
            ContactsMode::Export => {
                if matches!(key, Key::Enter | Key::Escape) {
                    self.contacts.export_json = None;
                    self.contacts.mode = ContactsMode::View;
                }
            }
            ContactsMode::ConfirmRemove => match key {
                Key::Char('y') | Key::Char('Y') => {
                    if let Some(contact) = self.contacts.pending_remove.take() {
                        let _ = self.remove_contact(contact.id);
                    }
                }
                Key::Char('n') | Key::Char('N') | Key::Escape => {
                    self.contacts.pending_remove = None;
                    self.contacts.mode = ContactsMode::View;
                }
                _ => {}
            },
            ContactsMode::View => {}
        }
    }

    fn submit_contact_import(&mut self) {
        let json = self.contacts.import_field.value().to_string();
        if json.trim().is_empty() {
            let msg = "paste contacts JSON to import".to_string();
            self.set_error(msg);
            return;
        }
        match self.mgr.contacts_import_json(&json, false) {
            Ok(report) => {
                self.contacts.import_field.clear();
                self.contacts.mode = ContactsMode::View;
                self.refresh_contacts();
                let imported = self.t("contacts.imported");
                let msg = format!(
                    "{imported}: {} (skipped {})",
                    report.imported, report.skipped
                );
                self.set_status(StatusKind::Success, msg);
            }
            Err(err) => self.set_error(err.to_string()),
        }
    }

    // ------------------------------------------------------------------
    // Settings
    // ------------------------------------------------------------------

    fn on_settings_key(&mut self, key: &Key) -> bool {
        match key {
            Key::ArrowUp => {
                self.settings.selected = self.settings.selected.saturating_sub(1);
            }
            Key::ArrowDown => {
                self.settings.selected = (self.settings.selected + 1).min(SETTINGS_ITEM_COUNT - 1);
            }
            Key::Home => self.settings.selected = 0,
            Key::End => self.settings.selected = SETTINGS_ITEM_COUNT - 1,
            Key::Enter => {
                self.activate_settings_item();
            }
            _ => return false,
        }
        true
    }

    fn activate_settings_item(&mut self) {
        match self.settings.selected {
            0 => {
                let url = self.mgr.settings().node_url.clone();
                self.settings.field.set_value(&url);
                self.settings.mode = SettingsMode::EditNode;
            }
            1 => {
                let next = match self.mgr.settings().theme {
                    Theme::Dark => Theme::Light,
                    Theme::Light => Theme::Dark,
                };
                let _ = self.set_theme(next);
            }
            2 => {
                let next = match self.mgr.settings().language {
                    Language::En => Language::Ru,
                    Language::Ru => Language::En,
                };
                let _ = self.set_language(next);
            }
            3 => {
                let secs = self.mgr.settings().autolock_secs.to_string();
                self.settings.autolock_field.set_value(&secs);
                self.settings.mode = SettingsMode::EditAutolock;
            }
            4 => {
                let enabled = self.mgr.settings().color;
                let _ = self.set_color(!enabled);
            }
            5 => {
                self.settings.password_form.clear_all();
                self.settings.mode = SettingsMode::ChangePassword;
            }
            6 => {
                let _ = self.test_connection();
            }
            7 => {
                self.lock_now();
            }
            _ => {}
        }
    }

    fn on_settings_modal_key(&mut self, key: &Key) {
        match self.settings.mode {
            SettingsMode::EditNode => match key {
                Key::Enter => {
                    let url = self.settings.field.value().trim().to_string();
                    if self.set_node_url(&url).is_ok() {
                        self.settings.mode = SettingsMode::View;
                    }
                }
                Key::Escape => {
                    self.settings.mode = SettingsMode::View;
                }
                Key::Tab | Key::BackTab => {}
                other => {
                    self.settings.field.handle_key(other);
                }
            },
            SettingsMode::EditAutolock => match key {
                Key::Enter => {
                    let text = self.settings.autolock_field.value().trim().to_string();
                    match text.parse::<u64>() {
                        Ok(secs) => {
                            if self.set_autolock_secs(secs).is_ok() {
                                self.settings.mode = SettingsMode::View;
                            }
                        }
                        Err(_) => {
                            let msg = "auto-lock must be a whole number of seconds (0 disables)"
                                .to_string();
                            self.set_error(msg);
                        }
                    }
                }
                Key::Escape => {
                    self.settings.mode = SettingsMode::View;
                }
                Key::Tab | Key::BackTab => {}
                other => {
                    self.settings.autolock_field.handle_key(other);
                }
            },
            SettingsMode::ChangePassword => {
                let event = self.settings.password_form.handle_key(key);
                match event {
                    FormEvent::Submit => {
                        let current = Zeroizing::new(
                            self.settings.password_form.fields[0].value().to_string(),
                        );
                        let new = Zeroizing::new(
                            self.settings.password_form.fields[1].value().to_string(),
                        );
                        let confirm = Zeroizing::new(
                            self.settings.password_form.fields[2].value().to_string(),
                        );
                        if new.as_str() != confirm.as_str() {
                            let msg = self.t("onboarding.mismatch");
                            self.set_error(msg);
                            self.settings.password_form.set_focus(2);
                        } else if self.change_password(&current, &new).is_err() {
                            self.settings.password_form.clear_all();
                        }
                    }
                    FormEvent::Cancel => {
                        self.settings.password_form.clear_all();
                        self.settings.mode = SettingsMode::View;
                    }
                    FormEvent::Changed | FormEvent::FocusChanged | FormEvent::Ignored => {}
                }
            }
            SettingsMode::View => {}
        }
    }

    // ------------------------------------------------------------------
    // Help
    // ------------------------------------------------------------------

    fn on_help_key(&mut self, key: &Key) -> bool {
        match key {
            Key::ArrowUp => {
                self.help.scroll = self.help.scroll.saturating_sub(1);
            }
            Key::ArrowDown => {
                self.help.scroll = self.help.scroll.saturating_add(1);
            }
            Key::PageUp => {
                self.help.scroll = self.help.scroll.saturating_sub(10);
            }
            Key::PageDown => {
                self.help.scroll = self.help.scroll.saturating_add(10);
            }
            Key::Home => self.help.scroll = 0,
            Key::End => self.help.scroll = usize::MAX / 4,
            _ => return false,
        }
        true
    }

    // ------------------------------------------------------------------
    // Onboarding
    // ------------------------------------------------------------------

    fn on_onboarding_key(&mut self, key: &Key) {
        match self.onboarding.step {
            OnboardingStep::Welcome => match key {
                Key::ArrowUp | Key::BackTab => {
                    self.onboarding.menu_index = (self.onboarding.menu_index + 2) % 3;
                }
                Key::ArrowDown | Key::Tab => {
                    self.onboarding.menu_index = (self.onboarding.menu_index + 1) % 3;
                }
                Key::Enter => self.activate_onboarding_menu_item(),
                Key::Char('d') | Key::Char('D') => {
                    self.onboarding.start_devnet = !self.onboarding.start_devnet;
                }
                Key::Char('q') | Key::Char('Q') => self.quit = true,
                Key::Escape => self.onboarding.menu_index = 0,
                _ => {}
            },
            OnboardingStep::Create => {
                let event = self.onboarding.create.handle_key(key);
                self.after_onboarding_form_event(OnboardingStep::Create, event);
            }
            OnboardingStep::Restore => {
                let event = self.onboarding.restore.handle_key(key);
                self.after_onboarding_form_event(OnboardingStep::Restore, event);
            }
            OnboardingStep::Import => {
                let event = self.onboarding.import.handle_key(key);
                self.after_onboarding_form_event(OnboardingStep::Import, event);
            }
            OnboardingStep::SeedBackup => {
                let event = self.onboarding.backup.handle_key(key);
                match event {
                    FormEvent::Submit => self.submit_seed_backup(),
                    FormEvent::Cancel => {
                        // The backup step cannot be skipped with Escape: the
                        // seed phrase must be shown and acknowledged explicitly.
                        self.onboarding.backup.fields[1].clear();
                    }
                    FormEvent::Changed | FormEvent::FocusChanged | FormEvent::Ignored => {}
                }
            }
            OnboardingStep::SeedRevealed => match key {
                Key::Enter => {
                    let ack = self.onboarding.ack.value().to_string();
                    let _ = self.try_ack_seed(&ack);
                }
                Key::Escape => {
                    // No escape hatch: only the explicit acknowledgement leaves
                    // this screen.
                }
                other => {
                    self.onboarding.ack.handle_key(other);
                }
            },
        }
    }

    fn activate_onboarding_menu_item(&mut self) {
        match self.onboarding.menu_index {
            0 => self.start_onboarding_form(OnboardingStep::Create),
            1 => self.start_onboarding_form(OnboardingStep::Restore),
            _ => self.start_onboarding_form(OnboardingStep::Import),
        }
    }

    fn after_onboarding_form_event(&mut self, step: OnboardingStep, event: FormEvent) {
        match event {
            FormEvent::Submit => match step {
                OnboardingStep::Create => self.submit_onboarding_create(),
                OnboardingStep::Restore => self.submit_onboarding_restore(),
                OnboardingStep::Import => self.submit_onboarding_import(),
                _ => {}
            },
            FormEvent::Cancel => {
                if step != OnboardingStep::SeedBackup {
                    self.onboarding.step = OnboardingStep::Welcome;
                    self.onboarding.menu_index = 0;
                }
            }
            FormEvent::Changed | FormEvent::FocusChanged | FormEvent::Ignored => {}
        }
    }

    fn submit_seed_backup(&mut self) {
        let phrase = self.onboarding.backup.fields[0].value().to_string();
        let password = Zeroizing::new(self.onboarding.backup.fields[1].value().to_string());
        let phrase_ok = phrase.trim() == SEED_CONFIRM_PHRASE;
        if self.try_reveal_seed(&phrase, &password).is_err() {
            // Never keep a rejected password around; leave the confirmation
            // phrase for correction when it was the problem.
            self.onboarding.backup.fields[1].clear();
            if phrase_ok {
                self.onboarding.backup.set_focus(1);
            } else {
                self.onboarding.backup.set_focus(0);
            }
        }
    }

    // ------------------------------------------------------------------
    // Lock screen
    // ------------------------------------------------------------------

    fn on_locked_key(&mut self, key: &Key) {
        if self.lock.wallets.is_empty() {
            let empty = self
                .mgr
                .list_wallets()
                .is_ok_and(|wallets| wallets.is_empty());
            if empty {
                self.screen = Screen::Onboarding;
                self.onboarding.step = OnboardingStep::Welcome;
                self.onboarding.menu_index = 0;
                return;
            }
            self.refresh_lock();
        }
        if self.lock.editing {
            match key {
                Key::Enter => self.submit_lock_password(),
                Key::Escape => {
                    self.lock.editing = false;
                    self.lock.password.clear();
                }
                Key::Tab | Key::BackTab => {}
                other => {
                    self.lock.password.handle_key(other);
                }
            }
            return;
        }
        match key {
            Key::ArrowUp | Key::BackTab => self.cycle_lock_wallet(-1),
            Key::ArrowDown | Key::Tab => self.cycle_lock_wallet(1),
            Key::Enter => {
                self.lock.editing = true;
                let msg = self.t("lock.enter");
                self.set_status(StatusKind::Info, msg);
            }
            Key::Char('r') | Key::Char('R') => {
                self.refresh_lock();
                let msg = self.t("lock.enter");
                self.set_status(StatusKind::Info, msg);
            }
            Key::Char('q') | Key::Char('Q') => self.quit = true,
            _ => {}
        }
    }

    fn cycle_lock_wallet(&mut self, delta: isize) {
        let len = self.lock.wallets.len();
        if len <= 1 {
            return;
        }
        let next = (self.lock.selected as isize + delta).rem_euclid(len as isize) as usize;
        self.lock.selected = next;
        self.lock.password.clear();
    }

    fn submit_lock_password(&mut self) {
        let password = Zeroizing::new(self.lock.password.value().to_string());
        self.lock.password.clear();
        if self.unlock_with_password(&password).is_err() {
            self.lock.editing = true;
            self.lock.password.clear();
        }
    }
}
