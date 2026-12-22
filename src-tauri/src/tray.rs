use crate::{
    config::{AppConfig, AppConfigEntry, Language},
    AppBranding,
};
use tauri::{
    menu::{CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    ToggleWindow,
    SwitchApp(String),
    ToggleMinimizeToTray,
    ToggleCloseToTray,
    OpenConfigFolder,
    OpenLogsFolder,
    CheckForUpdates,
    Quit,
}

pub fn format_tray_menu_id(action: &TrayAction) -> String {
    match action {
        TrayAction::ToggleWindow => "tray:toggle-window".to_string(),
        TrayAction::SwitchApp(id) => format!("tray:app:{id}"),
        TrayAction::ToggleMinimizeToTray => "tray:toggle-minimize".to_string(),
        TrayAction::ToggleCloseToTray => "tray:toggle-close".to_string(),
        TrayAction::OpenConfigFolder => "tray:open-config".to_string(),
        TrayAction::OpenLogsFolder => "tray:open-logs".to_string(),
        TrayAction::CheckForUpdates => "tray:check-updates".to_string(),
        TrayAction::Quit => "tray:quit".to_string(),
    }
}

pub fn parse_tray_menu_id(apps: &[AppConfigEntry], raw: &str) -> Option<TrayAction> {
    match raw {
        "tray:toggle-window" => Some(TrayAction::ToggleWindow),
        "tray:toggle-minimize" => Some(TrayAction::ToggleMinimizeToTray),
        "tray:toggle-close" => Some(TrayAction::ToggleCloseToTray),
        "tray:open-config" => Some(TrayAction::OpenConfigFolder),
        "tray:open-logs" => Some(TrayAction::OpenLogsFolder),
        "tray:check-updates" => Some(TrayAction::CheckForUpdates),
        "tray:quit" => Some(TrayAction::Quit),
        _ => {
            let app_id = raw.strip_prefix("tray:app:")?;
            apps.iter()
                .find(|a| a.id == app_id)
                .map(|a| TrayAction::SwitchApp(a.id.clone()))
        }
    }
}

pub fn build_tray_menu(
    app: &AppHandle,
    branding: AppBranding,
    config: &AppConfig,
) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let app_name = branding.name;
    let text = |en: &'static str, pt_br: &'static str| match config.language {
        Language::En => en,
        Language::PtBr => pt_br,
    };
    let mut menu_builder = MenuBuilder::new(app);

    let toggle_item = MenuItemBuilder::with_id(
        format_tray_menu_id(&TrayAction::ToggleWindow),
        format!("{} {app_name}", text("Show / Hide", "Mostrar / Ocultar")),
    )
    .build(app)?;
    menu_builder = menu_builder.item(&toggle_item).separator();

    for entry in &config.apps {
        let label = if entry.keep_alive {
            format!("{}  • {}", entry.name, text("Keep-alive", "Sempre ativo"))
        } else {
            entry.name.clone()
        };
        let item = MenuItemBuilder::with_id(
            format_tray_menu_id(&TrayAction::SwitchApp(entry.id.clone())),
            label,
        )
        .build(app)?;
        menu_builder = menu_builder.item(&item);
    }

    let minimize_item = CheckMenuItemBuilder::with_id(
        format_tray_menu_id(&TrayAction::ToggleMinimizeToTray),
        text("Minimize to tray", "Minimizar para a bandeja"),
    )
    .checked(config.minimize_to_tray)
    .build(app)?;

    let close_item = CheckMenuItemBuilder::with_id(
        format_tray_menu_id(&TrayAction::ToggleCloseToTray),
        text("Close to tray", "Fechar para a bandeja"),
    )
    .checked(config.close_to_tray)
    .build(app)?;

    let config_item = MenuItemBuilder::with_id(
        format_tray_menu_id(&TrayAction::OpenConfigFolder),
        text("Open config folder", "Abrir pasta de configuração"),
    )
    .build(app)?;

    let logs_item = MenuItemBuilder::with_id(
        format_tray_menu_id(&TrayAction::OpenLogsFolder),
        text("Open crash logs", "Abrir registros de falhas"),
    )
    .build(app)?;

    let quit_item = MenuItemBuilder::with_id(
        format_tray_menu_id(&TrayAction::Quit),
        format!("{} {app_name}", text("Quit", "Sair do")),
    )
    .build(app)?;

    menu_builder = menu_builder
        .separator()
        .item(&minimize_item)
        .item(&close_item)
        .item(&config_item)
        .item(&logs_item);
    if branding.updates_enabled {
        let updates_item = MenuItemBuilder::with_id(
            format_tray_menu_id(&TrayAction::CheckForUpdates),
            text("Check for updates", "Verificar atualizações"),
        )
        .build(app)?;
        menu_builder = menu_builder.item(&updates_item);
    }
    menu_builder.separator().item(&quit_item).build()
}

pub fn refresh_tray_menu(
    app: &AppHandle,
    branding: AppBranding,
    config: &AppConfig,
) {
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = build_tray_menu(app, branding, config) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

pub fn setup_tray<G, F>(
    app: &AppHandle,
    branding: AppBranding,
    config: &AppConfig,
    get_apps: G,
    on_action: F,
) -> tauri::Result<()>
where
    G: Fn(&AppHandle) -> Vec<AppConfigEntry> + Send + Sync + 'static,
    F: Fn(&AppHandle, TrayAction) + Send + Sync + 'static,
{
    let menu = build_tray_menu(app, branding, config)?;

    let action_cb = std::sync::Arc::new(on_action);
    let get_apps_cb = std::sync::Arc::new(get_apps);
    let menu_cb = action_cb.clone();
    let click_cb = action_cb;

    let mut tray_builder = TrayIconBuilder::with_id("main-tray")
        .tooltip(branding.name)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app_handle, event| {
            let current_apps = get_apps_cb(app_handle);
            if let Some(action) = parse_tray_menu_id(&current_apps, event.id().as_ref()) {
                let handle = app_handle.clone();
                let cb = menu_cb.clone();
                tauri::async_runtime::spawn(async move {
                    cb(&handle, action);
                });
            }
        })
        .on_tray_icon_event(move |tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let handle = tray.app_handle().clone();
                let cb = click_cb.clone();
                tauri::async_runtime::spawn(async move {
                    cb(&handle, TrayAction::ToggleWindow);
                });
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        tray_builder = tray_builder.icon(icon);
    }

    tray_builder.build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_config;

    #[test]
    fn tray_menu_id_roundtrips_and_rejects_unknown_apps() {
        let apps = default_config().apps;

        assert_eq!(
            parse_tray_menu_id(&apps, &format_tray_menu_id(&TrayAction::ToggleWindow)),
            Some(TrayAction::ToggleWindow)
        );
        assert_eq!(
            parse_tray_menu_id(
                &apps,
                &format_tray_menu_id(&TrayAction::SwitchApp("neria".to_string()))
            ),
            Some(TrayAction::SwitchApp("neria".to_string()))
        );
        assert_eq!(
            parse_tray_menu_id(&apps, &format_tray_menu_id(&TrayAction::ToggleMinimizeToTray)),
            Some(TrayAction::ToggleMinimizeToTray)
        );
        assert_eq!(
            parse_tray_menu_id(&apps, &format_tray_menu_id(&TrayAction::ToggleCloseToTray)),
            Some(TrayAction::ToggleCloseToTray)
        );
        assert_eq!(
            parse_tray_menu_id(&apps, &format_tray_menu_id(&TrayAction::OpenConfigFolder)),
            Some(TrayAction::OpenConfigFolder)
        );
        assert_eq!(
            parse_tray_menu_id(&apps, &format_tray_menu_id(&TrayAction::OpenLogsFolder)),
            Some(TrayAction::OpenLogsFolder)
        );
        assert_eq!(
            parse_tray_menu_id(&apps, &format_tray_menu_id(&TrayAction::CheckForUpdates)),
            Some(TrayAction::CheckForUpdates)
        );
        assert_eq!(
            parse_tray_menu_id(&apps, &format_tray_menu_id(&TrayAction::Quit)),
            Some(TrayAction::Quit)
        );

        assert_eq!(parse_tray_menu_id(&apps, "tray:app:evil-id"), None);
        assert_eq!(parse_tray_menu_id(&apps, "tray:unknown"), None);
        assert_eq!(parse_tray_menu_id(&apps, "garbage"), None);
    }
}
