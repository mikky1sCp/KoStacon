//! Frame composition: chrome, screen bodies, forms and the QR receive panel.
#![forbid(unsafe_code)]

use super::*;
use crate::input::TextField;
use crate::render::{render_screen, wrap_text, Line, Row, Style};
use crate::theme::Palette;
use kostacon_wallet_core::{format_atomic_kst, QrCode};

// ----------------------------------------------------------------------
// Small style helpers
// ----------------------------------------------------------------------

fn selected_style(palette: &Palette, selected: bool) -> Style {
    if selected {
        Style::new()
            .fg(palette.highlight_fg)
            .bg(palette.highlight_bg)
            .bold()
    } else {
        Style::new().fg(palette.text)
    }
}

fn muted_style(palette: &Palette) -> Style {
    Style::new().fg(palette.muted)
}

fn short_txid(txid: &str) -> String {
    if txid.chars().count() > 16 {
        let mut text: String = txid.chars().take(16).collect();
        text.push('…');
        text
    } else {
        txid.to_string()
    }
}

fn visible_start(selected: usize, visible: usize) -> usize {
    if visible == 0 || selected < visible {
        0
    } else {
        selected + 1 - visible
    }
}

fn status_style(kind: StatusKind, palette: &Palette) -> Style {
    match kind {
        StatusKind::Info => Style::new().fg(palette.muted),
        StatusKind::Success => Style::new().fg(palette.success),
        StatusKind::Error => Style::new().fg(palette.error).bold(),
        StatusKind::Working => Style::new().fg(palette.warning),
    }
}

// ----------------------------------------------------------------------
// Body builder
// ----------------------------------------------------------------------

struct Body {
    rows: Vec<Row>,
    width: usize,
}

impl Body {
    fn new(width: usize) -> Self {
        Self {
            rows: Vec::new(),
            width,
        }
    }

    fn blank(&mut self) {
        self.rows.push(Row::Styled(Line::new()));
    }

    /// Add wrapped, sanitized text with a one-cell left margin.
    fn wrapped(&mut self, text: &str, style: Style) {
        let available = self.width.saturating_sub(2).max(1);
        for line in wrap_text(text, available) {
            self.rows
                .push(Row::Styled(Line::styled(format!(" {line}"), style)));
        }
    }

    fn title(&mut self, text: &str, palette: &Palette) {
        self.wrapped(text, Style::new().fg(palette.primary).bold());
    }

    fn heading(&mut self, text: &str, palette: &Palette) {
        self.wrapped(text, Style::new().fg(palette.accent).bold());
    }

    fn muted(&mut self, text: &str, palette: &Palette) {
        self.wrapped(text, muted_style(palette));
    }

    fn text(&mut self, text: &str, palette: &Palette) {
        self.wrapped(text, Style::new().fg(palette.text));
    }

    fn warning(&mut self, text: &str, palette: &Palette) {
        self.wrapped(text, Style::new().fg(palette.warning));
    }

    fn kv(&mut self, label: &str, value: &str, palette: &Palette) {
        let mut line = Line::new();
        line.push(format!(" {label}: "), muted_style(palette));
        line.push(value, Style::new().fg(palette.text));
        self.rows.push(Row::Styled(line));
    }

    fn selectable_row(&mut self, marker: &str, label: &str, selected: bool, palette: &Palette) {
        let style = selected_style(palette, selected);
        self.rows.push(Row::Styled(Line::styled(
            format!(" {marker} {label}"),
            style,
        )));
    }
}

/// Render one labelled input field. The cursor is drawn as a highlighted cell
/// and secret fields only ever expose bullet characters.
fn push_field(
    body: &mut Body,
    field: &TextField,
    label: &str,
    focused: bool,
    editing: bool,
    palette: &Palette,
) {
    let active = focused && editing;
    let label_style = if active {
        Style::new().fg(palette.primary).bold()
    } else {
        muted_style(palette)
    };
    let marker = if active { "▸ " } else { "  " };
    body.rows.push(Row::Styled(Line::styled(
        format!(" {marker}{label}"),
        label_style,
    )));

    let input = Style::new().fg(palette.text).bg(palette.input_bg);
    let mut line = Line::new();
    line.push("   ", Style::new());
    line.push(" ", input);
    let shown = field.display_value();
    if shown.is_empty() {
        line.push(
            field.placeholder_text(),
            Style::new().fg(palette.muted).bg(palette.input_bg),
        );
    } else if active {
        let chars: Vec<char> = shown.chars().collect();
        let cursor = field.cursor().min(chars.len());
        let before: String = chars[..cursor].iter().collect();
        let at: String = chars
            .get(cursor)
            .map(char::to_string)
            .unwrap_or_else(|| " ".to_string());
        let after: String = chars.get(cursor + 1..).unwrap_or(&[]).iter().collect();
        line.push(before, input);
        line.push(
            at,
            Style::new().fg(palette.text).bg(palette.cursor_bg).bold(),
        );
        line.push(after, input);
    } else {
        line.push(shown, input);
    }
    line.push(" ", input);
    body.rows.push(Row::Styled(line));
}

// ----------------------------------------------------------------------
// Frame entry points
// ----------------------------------------------------------------------

impl App {
    /// Render the whole interface for a terminal of `width` × `height` cells.
    /// The returned string contains `height - 1` newlines and is ANSI-styled
    /// only when colour is enabled.
    pub fn render(&mut self, width: u16, height: u16) -> String {
        let width = usize::from(width.max(1));
        let height = usize::from(height.max(1));
        let colors = self.effective_color();
        let palette = self.palette();
        let rows = if self.screen.is_main() {
            self.main_frame(width, height, &palette)
        } else {
            self.modal_frame(width, height, &palette)
        };
        render_screen(&rows, width, height, colors)
    }

    fn chrome_rows(
        &mut self,
        width: usize,
        height: usize,
        palette: &Palette,
        header: Line,
    ) -> Vec<Row> {
        let mut rows = Vec::with_capacity(height);
        rows.push(Row::Styled(header));
        let body_height = height.saturating_sub(3);
        let mut body = self.build_body(width, body_height, palette);
        body.truncate(body_height);
        let missing = body_height - body.len();
        rows.extend(body);
        rows.extend(std::iter::repeat_n(Row::Styled(Line::new()), missing));
        rows.push(self.status_row(palette));
        rows.push(self.footer_row(palette));
        rows
    }

    fn main_frame(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        let header = self.main_header_row(width, palette);
        self.chrome_rows(width, height, palette, header)
    }

    fn modal_frame(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        let header = self.modal_header_row(palette);
        self.chrome_rows(width, height, palette, header)
    }

    fn main_header_row(&self, width: usize, palette: &Palette) -> Line {
        let brand_style = Style::new()
            .fg(palette.header_fg)
            .bg(palette.header_bg)
            .bold();
        let mut line = Line::new();
        line.push(format!(" {} ", self.t("app.title")), brand_style);
        line.push("  ", Style::new());
        for (index, screen) in Screen::MAIN.iter().enumerate() {
            let label = format!("{} {}", index + 1, self.t(screen.title_key()));
            let style = if *screen == self.screen {
                selected_style(palette, true)
            } else {
                muted_style(palette)
            };
            line.push(format!(" {label} "), style);
            line.push(" ", Style::new());
        }
        if line.width() <= width {
            return line;
        }

        // Narrow terminal: keep the full tab bar from being cut off in the
        // middle. The active screen is always visible; Tab and 1–8 still
        // switch screens and the footer repeats that hint.
        let mut compact = Line::new();
        compact.push(format!(" {} ", self.t("app.title")), brand_style);
        compact.push("  ", Style::new());
        let index = self.screen.main_index().unwrap_or(0) + 1;
        compact.push(
            format!(" {index} {} ", self.t(self.screen.title_key())),
            selected_style(palette, true),
        );
        compact.push("  ", Style::new());
        compact.push("Tab ⇄ screens", muted_style(palette));
        compact
    }

    fn modal_header_row(&self, palette: &Palette) -> Line {
        let mut line = Line::new();
        line.push(
            format!(" {} ", self.t("app.title")),
            Style::new()
                .fg(palette.header_fg)
                .bg(palette.header_bg)
                .bold(),
        );
        line.push("  ", Style::new());
        line.push(
            format!(" {} ", self.t(self.screen.title_key())),
            selected_style(palette, true),
        );
        line.push("  ", Style::new());
        line.push(
            format!(" {} ", self.t("app.testnet")),
            Style::new().fg(palette.warning).bold(),
        );
        line
    }

    fn status_row(&self, palette: &Palette) -> Row {
        Row::Styled(Line::styled(
            format!(" {}", self.status),
            status_style(self.status_kind, palette),
        ))
    }

    fn footer_row(&self, palette: &Palette) -> Row {
        Row::Styled(Line::styled(
            format!(" {}", self.footer_text()),
            muted_style(palette).dim(),
        ))
    }

    fn footer_text(&self) -> String {
        match self.screen {
            Screen::Onboarding => match self.onboarding.step {
                OnboardingStep::Welcome => "↑/↓ select · Enter continue · q quit".to_string(),
                OnboardingStep::SeedBackup => {
                    "Tab/↑/↓ fields · Enter reveal (SHOW SEED + password)".to_string()
                }
                OnboardingStep::SeedRevealed => {
                    "Type SAVED and press Enter to continue · seed phrase is never logged"
                        .to_string()
                }
                _ => "Tab/↑/↓ fields · Enter submit · Esc back".to_string(),
            },
            Screen::Locked => {
                if self.lock.editing {
                    "Type password · Enter unlock · Esc cancel · Ctrl+C quit".to_string()
                } else {
                    "↑/↓ or Tab wallet · Enter type password · r refresh · q quit".to_string()
                }
            }
            Screen::Dashboard => {
                "↑/↓ select · Enter history · r refresh · l lock · 1–8/Tab screens · ? help · q quit"
                    .to_string()
            }
            Screen::Send => match self.send.stage {
                SendStage::Confirm => {
                    "Type SEND then Enter to broadcast · Esc back".to_string()
                }
                SendStage::Sent => "Enter or Esc close receipt".to_string(),
                SendStage::Form if self.send.picker_open => {
                    "↑/↓ contact · Enter use · Esc close".to_string()
                }
                SendStage::Form if self.send.editing => {
                    "Tab/↑/↓ fields · Enter validate · Esc done · typing inserts text".to_string()
                }
                SendStage::Form => {
                    "Enter edit form · c contacts · r refresh · Tab next screen · Esc dashboard · ? help · q quit"
                        .to_string()
                }
            },
            Screen::Receive => {
                if self.receive.editing_amount {
                    "Type amount in KST · Enter apply · Esc cancel".to_string()
                } else {
                    "n new subaddress · a/Enter amount · z QR ASCII/ANSI · r refresh · Tab screens · ? help · q quit"
                        .to_string()
                }
            }
            Screen::History => {
                "↑/↓ select · f filter · r refresh · 1–8/Tab screens · ? help · q quit".to_string()
            }
            Screen::Subaddresses => {
                "↑/↓ select · n new subaddress · r refresh · 1–8/Tab screens · ? help · q quit"
                    .to_string()
            }
            Screen::Contacts => match self.contacts.mode {
                ContactsMode::View => {
                    "a add · e/Enter edit · d remove · i import · x export · ↑/↓ select · Tab screens · q quit"
                        .to_string()
                }
                ContactsMode::Form => {
                    "Tab/↑/↓ fields · Enter save · Esc cancel".to_string()
                }
                ContactsMode::Import => {
                    "Paste JSON · Enter import (merge) · Esc cancel".to_string()
                }
                ContactsMode::Export => {
                    "Select text in the terminal to copy · Esc close".to_string()
                }
                ContactsMode::ConfirmRemove => "y remove · n or Esc cancel".to_string(),
            },
            Screen::Settings => match self.settings.mode {
                SettingsMode::View => {
                    "↑/↓ select · Enter activate/toggle · r refresh · l lock · Tab screens · ? help · q quit"
                        .to_string()
                }
                SettingsMode::ChangePassword => {
                    "Tab/↑/↓ fields · Enter change password · Esc cancel".to_string()
                }
                _ => "Enter save · Esc cancel".to_string(),
            },
            Screen::Help => {
                "↑/↓ scroll · PgUp/PgDn page · Esc dashboard · Tab screens · ? help · q quit".to_string()
            }
        }
    }

    fn build_body(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        match self.screen {
            Screen::Dashboard => self.dashboard_body(width, palette),
            Screen::Send => self.send_body(width, palette),
            Screen::Receive => self.receive_body(width, height, palette),
            Screen::History => self.history_body(width, height, palette),
            Screen::Subaddresses => self.subaddresses_body(width, height, palette),
            Screen::Contacts => self.contacts_body(width, height, palette),
            Screen::Settings => self.settings_body(width, height, palette),
            Screen::Help => self.help_body(width, height, palette),
            Screen::Onboarding => self.onboarding_body(width, height, palette),
            Screen::Locked => self.lock_body(width, palette),
        }
    }

    // ------------------------------------------------------------------
    // Dashboard
    // ------------------------------------------------------------------

    fn dashboard_body(&mut self, width: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        body.title(&self.t("nav.dashboard"), palette);
        let wallet = self
            .mgr
            .current_wallet_name()
            .unwrap_or_else(|| "—".to_string());
        body.kv(&self.t("web.wallet"), &wallet, palette);
        body.kv(&self.t("dashboard.node"), &self.node_endpoint(), palette);
        body.blank();

        let totals = self.summary.as_ref().map(|summary| {
            (
                summary.balance.total,
                summary.balance.available,
                summary.balance.immature,
                summary.balance.spent,
                summary.height,
            )
        });
        match totals {
            Some((total, available, immature, spent, height)) => {
                let balance_label = self.t("dashboard.balance");
                let mut line = Line::new();
                line.push(format!(" {balance_label}: "), muted_style(palette));
                line.push(
                    format!("{} KST", format_atomic_kst(total)),
                    Style::new().fg(palette.primary).bold(),
                );
                body.rows.push(Row::Styled(line));
                body.kv(
                    &self.t("dashboard.available"),
                    &format!("{} KST", format_atomic_kst(available)),
                    palette,
                );
                body.kv(
                    &self.t("dashboard.immature"),
                    &format!("{} KST", format_atomic_kst(immature)),
                    palette,
                );
                body.kv(
                    &self.t("dashboard.spent"),
                    &format!("{} KST", format_atomic_kst(spent)),
                    palette,
                );
                body.kv(&self.t("dashboard.height"), &height.to_string(), palette);
            }
            None => {
                let offline = self.t("web.no_node");
                body.warning(&offline, palette);
                let syncing = self.t("node.syncing");
                body.muted(&syncing, palette);
            }
        }

        body.blank();
        body.heading(&self.t("dashboard.recent"), palette);
        let recent_all = self.history_rows_for(HistoryFilter::All);
        if recent_all.is_empty() {
            let empty = self.t("dashboard.no_transactions");
            body.muted(&empty, palette);
            return body.rows;
        }
        let recent: Vec<HistoryRow> = recent_all.into_iter().rev().take(5).collect();
        let max = recent.len().saturating_sub(1);
        self.dashboard.recent_selected = self.dashboard.recent_selected.min(max);
        for (index, row) in recent.iter().enumerate() {
            let selected = index == self.dashboard.recent_selected;
            let marker = if selected { "▸" } else { " " };
            let kind = if row.kind == "coinbase" {
                self.t("history.coinbase")
            } else {
                self.t("history.received")
            };
            let status = if row.spent {
                self.t("history.spent")
            } else if row.immature {
                self.t("history.immature")
            } else {
                self.t("history.confirmed")
            };
            let text = format!(
                "{marker} #{}  {}  {} KST  {}  {}",
                row.height,
                kind,
                row.amount_kst,
                status,
                short_txid(&row.txid)
            );
            body.rows.push(Row::Styled(Line::styled(
                format!(" {text}"),
                selected_style(palette, selected),
            )));
        }
        body.rows
    }

    // ------------------------------------------------------------------
    // Send
    // ------------------------------------------------------------------

    fn send_body(&mut self, width: usize, palette: &Palette) -> Vec<Row> {
        if self.send.picker_open && self.send.stage == SendStage::Form {
            return self.send_picker_body(width, palette);
        }
        let mut body = Body::new(width);
        match self.send.stage {
            SendStage::Form => {
                body.title(&self.t("send.title"), palette);
                let available = format!("{} KST", format_atomic_kst(self.send_available_atomic()));
                body.kv(&self.t("send.available"), &available, palette);
                body.blank();
                let focus = if self.send.editing {
                    self.send.form.focus
                } else {
                    usize::MAX
                };
                for index in 0..self.send.form.fields.len() {
                    if index == 3 {
                        body.blank();
                    }
                    let label = self.t(self.send.form.fields[index].label_key());
                    push_field(
                        &mut body,
                        &self.send.form.fields[index],
                        &label,
                        focus == index,
                        self.send.editing,
                        palette,
                    );
                }
                body.blank();
                let fee_hint = if self.send.form.fields[2].is_empty() {
                    self.t("send.fee_hint")
                } else {
                    self.t("send.warning")
                };
                body.muted(&fee_hint, palette);
            }
            SendStage::Confirm => {
                body.title(&self.t("send.confirm"), palette);
                if let Some(validated) = self.send.validated.clone() {
                    let label = self.t("send.recipient");
                    body.wrapped(
                        &format!("{label}: {}", validated.address_string),
                        Style::new().fg(palette.text),
                    );
                    body.kv(
                        &self.t("send.amount"),
                        &format!("{} KST", format_atomic_kst(validated.amount_atomic)),
                        palette,
                    );
                    body.kv(
                        &self.t("send.fee"),
                        &format!("{} KST", format_atomic_kst(validated.fee_atomic)),
                        palette,
                    );
                    body.kv(
                        &self.t("dashboard.balance"),
                        &format!("{} KST", format_atomic_kst(validated.total_atomic)),
                        palette,
                    );
                }
                body.blank();
                let warning = self.t("send.warning");
                body.warning(&warning, palette);
                let help = self.t("send.confirm_help");
                body.muted(&help, palette);
                body.blank();
                let label = self.t("send.confirm_phrase");
                push_field(&mut body, &self.send.confirm, &label, true, true, palette);
            }
            SendStage::Sent => {
                let success = self.t("send.success");
                body.title(&success, palette);
                if let Some(receipt) = self.send.receipt.clone() {
                    body.kv(&self.t("send.txid"), &receipt.txid, palette);
                    let label = self.t("send.recipient");
                    body.wrapped(
                        &format!("{label}: {}", receipt.recipient),
                        Style::new().fg(palette.text),
                    );
                    body.kv(
                        &self.t("send.amount"),
                        &format!("{} KST", format_atomic_kst(receipt.amount_atomic)),
                        palette,
                    );
                    body.kv(
                        &self.t("send.fee"),
                        &format!("{} KST", format_atomic_kst(receipt.fee_atomic)),
                        palette,
                    );
                    body.kv(&self.t("history.status"), &receipt.status, palette);
                }
                body.blank();
                body.muted(
                    "Never share this txid as proof of identity; it is public chain data.",
                    palette,
                );
            }
        }
        body.rows
    }

    fn send_picker_body(&mut self, width: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        body.title("Select contact", palette);
        let contacts = self.contacts.items.clone();
        if contacts.is_empty() {
            let empty = self.t("contacts.empty");
            body.muted(&empty, palette);
            return body.rows;
        }
        let index = self.send.picker_index.min(contacts.len() - 1);
        self.send.picker_index = index;
        for (position, contact) in contacts.iter().enumerate() {
            let selected = position == index;
            let text = format!("{}  —  {}", contact.name, contact.address);
            body.selectable_row(if selected { "▸" } else { " " }, &text, selected, palette);
        }
        body.blank();
        let warning = self.t("contacts.subtitle");
        body.muted(&warning, palette);
        body.rows
    }

    // ------------------------------------------------------------------
    // Receive
    // ------------------------------------------------------------------

    fn receive_body(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        body.title(&self.t("receive.title"), palette);
        let subtitle = self.t("receive.subtitle");
        body.muted(&subtitle, palette);
        body.blank();

        let address = self
            .receive
            .address
            .as_ref()
            .map(|info| info.address.clone());
        let uri = self.receive_uri();
        match &address {
            Some(address) => {
                let label = self.t("receive.address");
                body.wrapped(&format!("{label}:"), muted_style(palette));
                body.wrapped(address, Style::new().fg(palette.accent).bold());
                if let Some(uri) = &uri {
                    let label = self.t("receive.uri");
                    body.wrapped(&format!("{label}:"), muted_style(palette));
                    body.wrapped(uri, Style::new().fg(palette.text));
                }
            }
            None => {
                let empty = self.t("subaddresses.empty");
                body.warning(&empty, palette);
            }
        }

        if self.receive.editing_amount {
            let label = self.t("receive.amount_optional");
            push_field(
                &mut body,
                &self.receive.amount_field,
                &label,
                true,
                true,
                palette,
            );
        } else if let Some(amount) = self.receive.amount_atomic {
            let value = format!("{} KST", format_atomic_kst(amount));
            body.kv(&self.t("receive.amount_optional"), &value, palette);
        }

        if let Some(uri) = &uri {
            body.blank();
            let available_rows = height.saturating_sub(body.rows.len());
            self.push_qr(&mut body, uri, width, available_rows, palette);
        }
        body.rows
    }

    fn push_qr(
        &self,
        body: &mut Body,
        uri: &str,
        width: usize,
        available_rows: usize,
        palette: &Palette,
    ) {
        let code = match QrCode::encode(uri) {
            Ok(code) => code,
            Err(err) => {
                let msg = format!("QR error: {err}");
                body.rows.push(Row::Styled(Line::styled(
                    format!(" {msg}"),
                    Style::new().fg(palette.error),
                )));
                return;
            }
        };
        let cells = code.size() + 8;
        let ascii = self.receive.ascii || !self.effective_color();
        let rows_needed = if ascii { cells } else { cells.div_ceil(2) };
        if available_rows < rows_needed {
            // Never show a vertically cropped QR code: a partial code is not
            // scannable. The user can enlarge the window or press z to try the
            // other renderer.
            body.warning(
                "Terminal too short for the QR code. Enlarge the window or press z to switch renderers.",
                palette,
            );
            return;
        }
        if ascii {
            // Plain mode: two characters per module, no ANSI. Used on request
            // and automatically when colours are disabled.
            let required = cells * 2;
            if required + 1 > width {
                body.warning(
                    "Terminal too narrow for the QR code. Enlarge the window or press z for ANSI mode.",
                    palette,
                );
                return;
            }
            let left = width.saturating_sub(required) / 2;
            for line in code.render_ascii().lines() {
                let text = format!("{}{}", " ".repeat(left), line);
                body.rows.push(Row::Styled(Line::styled(
                    text,
                    Style::new().fg(palette.text),
                )));
            }
        } else {
            // The core renderer emits its own SGR sequences; keep those rows
            // raw so the cell layer cannot split or re-encode them.
            if cells + 1 > width {
                body.warning(
                    "Terminal too narrow for the QR code. Enlarge the window or press z for ASCII mode.",
                    palette,
                );
                return;
            }
            let left = width.saturating_sub(cells) / 2;
            let right = width.saturating_sub(left + cells);
            for line in code.render_ansi_half_blocks().lines() {
                let raw = format!("{}{}{}", " ".repeat(left), line, " ".repeat(right));
                body.rows.push(Row::Raw(raw));
            }
        }
    }

    // ------------------------------------------------------------------
    // History
    // ------------------------------------------------------------------

    fn history_body(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        body.title(&self.t("history.title"), palette);

        let mut filter_line = Line::new();
        filter_line.push(
            format!(" {}: ", self.t("history.filter")),
            muted_style(palette),
        );
        for filter in HistoryFilter::ALL {
            let selected = filter == self.history.filter;
            filter_line.push(
                format!(" {} ", self.t(filter.label_key())),
                selected_style(palette, selected),
            );
            filter_line.push(" ", Style::new());
        }
        body.rows.push(Row::Styled(filter_line));

        let rows = self.visible_history();
        if rows.is_empty() {
            body.blank();
            let empty = self.t("history.empty");
            body.muted(&empty, palette);
            return body.rows;
        }
        let count = rows.len();
        self.history.selected = self.history.selected.min(count - 1);
        let header = format!(
            " {:>8}  {:<10}  {:>16}  {:<11}  {}",
            self.t("history.height"),
            self.t("history.kind"),
            self.t("history.amount"),
            self.t("history.status"),
            self.t("history.txid"),
        );
        body.rows.push(Row::Styled(Line::styled(
            header,
            Style::new().fg(palette.muted).bold(),
        )));
        let prefix = body.rows.len();
        let visible = height.saturating_sub(prefix).max(1);
        let start = visible_start(self.history.selected, visible);
        for (position, row) in rows.iter().enumerate().skip(start).take(visible) {
            let selected = position == self.history.selected;
            let marker = if selected { "▸" } else { " " };
            let kind = if row.kind == "coinbase" {
                self.t("history.coinbase")
            } else {
                self.t("history.received")
            };
            let status = if row.spent {
                self.t("history.spent")
            } else if row.immature {
                self.t("history.immature")
            } else {
                self.t("history.confirmed")
            };
            let text = format!(
                "{marker}{:>8}  {:<10}  {:>16}  {:<11}  {}",
                row.height,
                kind,
                row.amount_kst,
                status,
                short_txid(&row.txid)
            );
            body.rows.push(Row::Styled(Line::styled(
                format!(" {text}"),
                selected_style(palette, selected),
            )));
        }
        body.rows
    }

    // ------------------------------------------------------------------
    // Subaddresses
    // ------------------------------------------------------------------

    fn subaddresses_body(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        body.title(&self.t("subaddresses.title"), palette);
        let subtitle = self.t("subaddresses.subtitle");
        body.muted(&subtitle, palette);
        let rows = self.subaddresses.items.clone();
        if rows.is_empty() {
            body.blank();
            let empty = self.t("subaddresses.empty");
            body.muted(&empty, palette);
            return body.rows;
        }
        let count = rows.len();
        self.subaddresses.selected = self.subaddresses.selected.min(count - 1);
        let header = format!(
            "   {:>5}  {:<9}  {}",
            self.t("subaddresses.index"),
            self.t("subaddresses.type"),
            self.t("subaddresses.address"),
        );
        body.rows.push(Row::Styled(Line::styled(
            header,
            Style::new().fg(palette.muted).bold(),
        )));
        let prefix = body.rows.len();
        let visible = height.saturating_sub(prefix).max(1);
        let start = visible_start(self.subaddresses.selected, visible);
        for (position, info) in rows.iter().enumerate().skip(start).take(visible) {
            let selected = position == self.subaddresses.selected;
            let marker = if selected { "▸" } else { " " };
            let current = if info.is_current { "●" } else { " " };
            let kind = if info.is_subaddress {
                self.t("subaddresses.sub")
            } else {
                self.t("subaddresses.main")
            };
            let text = format!(
                "{marker}{current}{:>5}  {:<9}  {}",
                info.index, kind, info.address
            );
            body.rows.push(Row::Styled(Line::styled(
                format!(" {text}"),
                selected_style(palette, selected),
            )));
        }
        body.rows
    }

    // ------------------------------------------------------------------
    // Contacts
    // ------------------------------------------------------------------

    fn contacts_body(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        match self.contacts.mode {
            ContactsMode::View => {
                body.title(&self.t("contacts.title"), palette);
                let subtitle = self.t("contacts.subtitle");
                body.muted(&subtitle, palette);
                body.blank();
                let contacts = self.contacts.items.clone();
                if contacts.is_empty() {
                    let empty = self.t("contacts.empty");
                    body.muted(&empty, palette);
                    return body.rows;
                }
                let count = contacts.len();
                self.contacts.selected = self.contacts.selected.min(count - 1);
                let visible = height.saturating_sub(4).max(1);
                let start = visible_start(self.contacts.selected, visible);
                for (position, contact) in contacts.iter().enumerate().skip(start).take(visible) {
                    let selected = position == self.contacts.selected;
                    let marker = if selected { "▸" } else { " " };
                    let mut text = format!("{}  —  {}", contact.name, contact.address);
                    if !contact.note.is_empty() {
                        text.push_str("  (");
                        text.push_str(&contact.note);
                        text.push(')');
                    }
                    body.selectable_row(marker, &text, selected, palette);
                }
            }
            ContactsMode::Form => {
                let title = if self.contacts.edit_id.is_some() {
                    self.t("contacts.edit")
                } else {
                    self.t("contacts.add")
                };
                body.title(&title, palette);
                body.blank();
                let focus = self.contacts.form.focus;
                for index in 0..self.contacts.form.fields.len() {
                    let label = self.t(self.contacts.form.fields[index].label_key());
                    push_field(
                        &mut body,
                        &self.contacts.form.fields[index],
                        &label,
                        focus == index,
                        true,
                        palette,
                    );
                }
            }
            ContactsMode::Import => {
                body.title(&self.t("contacts.import"), palette);
                body.muted(
                    "Paste contacts JSON (a list or {version, contacts}). Imported contacts are merged with the existing book.",
                    palette,
                );
                body.blank();
                let label = self.t("contacts.import");
                push_field(
                    &mut body,
                    &self.contacts.import_field,
                    &label,
                    true,
                    true,
                    palette,
                );
            }
            ContactsMode::Export => {
                body.title(&self.t("contacts.export"), palette);
                body.muted(
                    "Contacts JSON is shown below. Select it with the terminal's text selection, or press Esc to close.",
                    palette,
                );
                body.blank();
                if let Some(json) = &self.contacts.export_json {
                    for line in json.lines() {
                        body.rows.push(Row::Styled(Line::styled(
                            line.to_string(),
                            Style::new().fg(palette.text),
                        )));
                    }
                }
            }
            ContactsMode::ConfirmRemove => {
                let title = self.t("contacts.confirm_remove");
                body.title(&title, palette);
                body.blank();
                if let Some(contact) = &self.contacts.pending_remove {
                    let name = contact.name.clone();
                    let address = contact.address.clone();
                    body.wrapped(
                        &format!("{name} — {address}"),
                        Style::new().fg(palette.text),
                    );
                }
                body.blank();
                body.warning(
                    "y removes the contact permanently · n or Esc keeps it",
                    palette,
                );
            }
        }
        body.rows
    }

    // ------------------------------------------------------------------
    // Settings
    // ------------------------------------------------------------------

    fn settings_body(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        body.title(&self.t("settings.title"), palette);
        let subtitle = self.t("settings.subtitle");
        body.muted(&subtitle, palette);
        body.blank();

        if self.settings.mode == SettingsMode::ChangePassword {
            let heading = self.t("settings.password");
            body.heading(&heading, palette);
            body.blank();
            let focus = self.settings.password_form.focus;
            for index in 0..self.settings.password_form.fields.len() {
                let label = self.t(self.settings.password_form.fields[index].label_key());
                push_field(
                    &mut body,
                    &self.settings.password_form.fields[index],
                    &label,
                    focus == index,
                    true,
                    palette,
                );
            }
            return body.rows;
        }

        let settings = self.mgr.settings().clone();
        let items: Vec<(String, String)> = vec![
            (self.t("settings.node"), settings.node_url.clone()),
            (
                self.t("settings.theme"),
                self.t(match settings.theme {
                    Theme::Dark => "settings.dark",
                    Theme::Light => "settings.light",
                }),
            ),
            (
                self.t("settings.language"),
                self.t(match settings.language {
                    Language::En => "settings.english",
                    Language::Ru => "settings.russian",
                }),
            ),
            (
                self.t("settings.autolock"),
                if settings.autolock_secs == 0 {
                    format!("0 ({})", self.t("settings.never"))
                } else {
                    settings.autolock_secs.to_string()
                },
            ),
            (
                self.t("settings.color"),
                self.t(if settings.color {
                    "common.yes"
                } else {
                    "common.no"
                }),
            ),
            (self.t("settings.password"), String::new()),
            (self.t("settings.test_connection"), String::new()),
            (self.t("settings.lock_now"), String::new()),
        ];
        for (index, (_, value)) in items.iter().enumerate() {
            let selected = index == self.settings.selected;
            let marker = if selected { "▸" } else { " " };
            let mut line = Line::new();
            line.push(
                format!(" {marker} {} ", items[index].0),
                selected_style(palette, selected),
            );
            if !value.is_empty() {
                line.push(format!("— {value}"), Style::new().fg(palette.text));
            }
            body.rows.push(Row::Styled(line));
        }
        if let Some(node) = &self.options.node_override {
            body.blank();
            body.warning(
                &format!("--node override active for this run: {node}"),
                palette,
            );
        }
        match self.settings.mode {
            SettingsMode::EditNode => {
                body.blank();
                let label = self.t("settings.node");
                push_field(&mut body, &self.settings.field, &label, true, true, palette);
                let help = self.t("settings.node_help");
                body.muted(&help, palette);
            }
            SettingsMode::EditAutolock => {
                body.blank();
                let label = self.t("settings.autolock");
                push_field(
                    &mut body,
                    &self.settings.autolock_field,
                    &label,
                    true,
                    true,
                    palette,
                );
                let help = self.t("settings.autolock_help");
                body.muted(&help, palette);
            }
            SettingsMode::View | SettingsMode::ChangePassword => {}
        }
        let _ = height;
        body.rows
    }

    // ------------------------------------------------------------------
    // Help
    // ------------------------------------------------------------------

    fn help_body(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        body.title(&self.t("help.title"), palette);
        body.blank();

        let section = |body: &mut Body, heading_key: &str, text: &str| {
            body.heading(&self.t(heading_key), palette);
            body.text(text, palette);
            body.blank();
        };
        section(&mut body, "help.about", &self.t("help.about_text"));
        section(&mut body, "help.keys", &self.t("help.keys_tui"));
        section(&mut body, "help.security", &self.t("help.security_text"));
        section(&mut body, "help.docs", &self.t("help.docs_text"));

        body.heading(&self.t("help.version"), palette);
        body.text(
            &format!(
                "{} · {}",
                env!("CARGO_PKG_VERSION"),
                self.t("help.protocol")
            ),
            palette,
        );
        body.blank();
        let testnet = format!("{}: {}", self.t("help.testnet"), self.t("app.testnet"));
        body.warning(&testnet, palette);
        body.muted(&self.t("help.offline"), palette);
        body.blank();

        let total = body.rows.len();
        let max_scroll = total.saturating_sub(height.max(1));
        self.help.scroll = self.help.scroll.min(max_scroll);
        body.rows
            .into_iter()
            .skip(self.help.scroll)
            .take(height.max(1))
            .collect()
    }

    // ------------------------------------------------------------------
    // Onboarding
    // ------------------------------------------------------------------

    fn onboarding_body(&mut self, width: usize, height: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        match self.onboarding.step {
            OnboardingStep::Welcome => {
                let welcome = self.t("onboarding.welcome");
                body.title(&welcome, palette);
                let subtitle = self.t("onboarding.subtitle");
                body.muted(&subtitle, palette);
                body.blank();
                let options = [
                    ("onboarding.create", "onboarding.create_help"),
                    ("onboarding.restore", "onboarding.restore_help"),
                    ("onboarding.import_backup", "onboarding.import_help"),
                ];
                for (index, (label_key, _)) in options.iter().enumerate() {
                    let selected = index == self.onboarding.menu_index;
                    let marker = if selected { "▸" } else { " " };
                    let label = self.t(label_key);
                    body.selectable_row(marker, &label, selected, palette);
                }
                body.blank();
                let help_key = options[self.onboarding.menu_index.min(2)].1;
                let help = self.t(help_key);
                body.text(&help, palette);
                body.blank();
                let node_choice = if self.onboarding.start_devnet {
                    self.t("onboarding.local_devnet_on")
                } else {
                    self.t("onboarding.local_devnet_off")
                };
                body.text(&node_choice, palette);
                body.blank();
                let seed_intro = self.t("onboarding.seed_intro");
                body.warning(&seed_intro, palette);
            }
            OnboardingStep::Create => {
                let title = self.t("onboarding.create");
                body.title(&title, palette);
                let help = self.t("onboarding.create_help");
                body.muted(&help, palette);
                body.blank();
                let labels: Vec<String> = self
                    .onboarding
                    .create
                    .fields
                    .iter()
                    .map(|field| self.t(field.label_key()))
                    .collect();
                let focus = self.onboarding.create.focus;
                for (index, label) in labels.iter().enumerate() {
                    push_field(
                        &mut body,
                        &self.onboarding.create.fields[index],
                        label,
                        focus == index,
                        true,
                        palette,
                    );
                }
                body.blank();
                let password = self.onboarding.create.fields[1].value();
                if let Some((score, label, feedback)) = self.password_strength_hint(password) {
                    let filled = usize::from(score.min(4));
                    let bar = format!("{}{}", "█".repeat(filled), "░".repeat(4 - filled));
                    let colour = match score {
                        0 | 1 => palette.error,
                        2 => palette.warning,
                        _ => palette.success,
                    };
                    let strength_label = self.t("onboarding.password_strength");
                    let mut line = Line::new();
                    line.push(format!(" {strength_label}: "), muted_style(palette));
                    line.push(bar, Style::new().fg(colour).bold());
                    line.push(format!("  {label}"), Style::new().fg(colour).bold());
                    body.rows.push(Row::Styled(line));
                    if !feedback.is_empty() {
                        body.muted(&feedback, palette);
                    }
                }
                let hint = self.t("onboarding.password_hint");
                body.muted(&hint, palette);
            }
            OnboardingStep::SeedBackup => {
                let title = self.t("generate.title");
                body.title(&title, palette);
                let intro = self.t("onboarding.seed_intro");
                body.warning(&intro, palette);
                let hint = self.t("onboarding.seed_confirm_hint");
                body.text(&hint, palette);
                body.blank();
                let labels: Vec<String> = self
                    .onboarding
                    .backup
                    .fields
                    .iter()
                    .map(|field| self.t(field.label_key()))
                    .collect();
                let focus = self.onboarding.backup.focus;
                for (index, label) in labels.iter().enumerate() {
                    push_field(
                        &mut body,
                        &self.onboarding.backup.fields[index],
                        label,
                        focus == index,
                        true,
                        palette,
                    );
                }
                body.blank();
                let prompt = self.t("generate.password_prompt");
                body.muted(&prompt, palette);
            }
            OnboardingStep::SeedRevealed => {
                let title = self.t("generate.title");
                body.title(&title, palette);
                let warning = self.t("generate.warning_title");
                body.wrapped(&warning, Style::new().fg(palette.warning).bold());
                let body_warning = self.t("generate.warning_body");
                body.warning(&body_warning, palette);
                body.blank();
                if let Some(phrase) = self.onboarding.revealed.as_deref() {
                    let words: Vec<&str> = phrase.split_whitespace().collect();
                    let columns = if width >= 92 {
                        4
                    } else if width >= 56 {
                        2
                    } else {
                        1
                    };
                    let cell = (width.saturating_sub(2) / columns).max(12);
                    for (chunk_index, chunk) in words.chunks(columns).enumerate() {
                        let mut text = String::from(" ");
                        for (offset, word) in chunk.iter().enumerate() {
                            let number = chunk_index * columns + offset + 1;
                            let entry = format!(
                                "{number:>2}. {word:<width$}",
                                width = cell.saturating_sub(5)
                            );
                            text.push_str(&entry);
                            if offset + 1 < chunk.len() {
                                text.push(' ');
                            }
                        }
                        body.rows.push(Row::Styled(Line::styled(
                            text,
                            Style::new().fg(palette.text).bold(),
                        )));
                    }
                }
                body.blank();
                let ack_label = self.t("generate.confirm");
                push_field(
                    &mut body,
                    &self.onboarding.ack,
                    &ack_label,
                    true,
                    true,
                    palette,
                );
                body.muted(
                    "Type SAVED and press Enter to continue. This screen cannot be skipped.",
                    palette,
                );
            }
            OnboardingStep::Restore => {
                let title = self.t("onboarding.restore");
                body.title(&title, palette);
                let help = self.t("onboarding.restore_help");
                body.muted(&help, palette);
                body.blank();
                let labels: Vec<String> = self
                    .onboarding
                    .restore
                    .fields
                    .iter()
                    .map(|field| self.t(field.label_key()))
                    .collect();
                let focus = self.onboarding.restore.focus;
                for (index, label) in labels.iter().enumerate() {
                    push_field(
                        &mut body,
                        &self.onboarding.restore.fields[index],
                        label,
                        focus == index,
                        true,
                        palette,
                    );
                }
                body.blank();
                let height_help = self.t("onboarding.start_height_help");
                body.muted(&height_help, palette);
                body.muted(
                    &format!("Restore gap: {} subaddresses", RESTORE_ADDRESS_GAP),
                    palette,
                );
            }
            OnboardingStep::Import => {
                let title = self.t("onboarding.import_backup");
                body.title(&title, palette);
                let help = self.t("onboarding.import_help");
                body.muted(&help, palette);
                body.blank();
                let labels: Vec<String> = self
                    .onboarding
                    .import
                    .fields
                    .iter()
                    .map(|field| self.t(field.label_key()))
                    .collect();
                let focus = self.onboarding.import.focus;
                for (index, label) in labels.iter().enumerate() {
                    push_field(
                        &mut body,
                        &self.onboarding.import.fields[index],
                        label,
                        focus == index,
                        true,
                        palette,
                    );
                }
                body.blank();
                let warning = self.t("backup.warning");
                body.muted(&warning, palette);
            }
        }
        let _ = height;
        body.rows
    }

    // ------------------------------------------------------------------
    // Lock screen
    // ------------------------------------------------------------------

    fn lock_body(&mut self, width: usize, palette: &Palette) -> Vec<Row> {
        let mut body = Body::new(width);
        let title = self.t("lock.title");
        body.title(&title, palette);
        let help = self.t("lock.enter");
        body.muted(&help, palette);
        body.blank();
        if self.lock.wallets.is_empty() {
            let msg = self.t("wallet.not_found");
            body.warning(&msg, palette);
            return body.rows;
        }
        let wallets = self.lock.wallets.clone();
        if wallets.len() == 1 {
            let name = wallets[0].name.clone();
            body.kv(&self.t("web.wallet"), &name, palette);
        } else {
            body.heading(&self.t("wallet.select"), palette);
            for (index, wallet) in wallets.iter().enumerate() {
                let selected = index == self.lock.selected;
                let marker = if selected { "▸" } else { " " };
                let lock_state = if wallet.unlocked {
                    self.t("common.unlocked")
                } else {
                    self.t("common.locked")
                };
                let label = format!("{}  ({lock_state})", wallet.name);
                body.selectable_row(marker, &label, selected, palette);
            }
        }
        body.blank();
        if self.lock.editing {
            let label = self.t("lock.password");
            push_field(&mut body, &self.lock.password, &label, true, true, palette);
            body.muted(
                "The password is never stored, logged or shown; it is used only to decrypt the wallet.",
                palette,
            );
        } else {
            body.muted("Press Enter to type your wallet password.", palette);
        }
        body.rows
    }
}
