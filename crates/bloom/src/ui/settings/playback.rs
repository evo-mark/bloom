//! Settings → Playback.

use super::*;

/// Settings → Playback: starting playback, music, discs and their keys.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        keys_state,
        open_select,
        ..
    } = model;
    d.child(section_heading(t!("settings.starting_playback")))
        .child(setting_row(
            "restart-playback",
            t!("settings.restart_playback"),
            t!("settings.restart_playback_info"),
            select(
                RESTART_PLAYBACK,
                &RestartPlayback::ALL.map(|v| (restart_label(v), v)),
                config.general.restart_playback,
                open_select == Some(RESTART_PLAYBACK),
                |view, value, cx| view.set_restart_playback(value, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "play-on-insert",
            t!("settings.play_on_insert"),
            t!("settings.play_on_insert_info"),
            select(
                PLAY_ON_INSERT,
                &PlayOnInsert::ALL.map(|v| (play_on_insert_label(v), v)),
                config.general.play_on_insert,
                open_select == Some(PLAY_ON_INSERT),
                |view, value, cx| view.set_play_on_insert(value, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "while-playing",
            t!("settings.while_playing"),
            t!("settings.while_playing_info"),
            select(
                WHILE_PLAYING,
                &WhilePlaying::ALL.map(|v| (while_playing_label(v), v)),
                config.general.while_playing,
                open_select == Some(WHILE_PLAYING),
                |view, value, cx| view.set_while_playing(value, cx),
                cx,
            ),
        ))
        .child(section_heading(t!("settings.music_playback")))
        .child(setting_row(
            "queue-album",
            t!("settings.queue_album"),
            t!("settings.queue_album_info"),
            switch(
                "queue-album-switch",
                config.general.queue_album,
                |view, on, cx| view.set_queue_album(on, cx),
                cx,
            ),
        ))
        .child(section_heading(t!("settings.tv_shows")))
        .child(setting_row(
            "skip-intros",
            t!("settings.skip_intros"),
            t!("settings.skip_intros_info"),
            select(
                SKIP_INTROS,
                &SkipIntros::ALL.map(|v| (skip_intros_label(v), v)),
                config.video.skip_intros,
                open_select == Some(SKIP_INTROS),
                |view, value, cx| view.update_config(|c| c.video.skip_intros = value, cx),
                cx,
            ),
        ))
        .child(section_heading(t!("settings.bluray_discs")))
        .child(setting_row(
            "region",
            t!("settings.region"),
            t!("settings.region_info"),
            select(
                REGION,
                &[AUTO_REGION, "A", "B", "C"].map(|v| (t!(format!("settings.region_{v}")), v)),
                config
                    .player
                    .fixed_region()
                    .map_or(AUTO_REGION, |r| r.letter()),
                open_select == Some(REGION),
                |view, value, cx| view.update_config(|c| c.player.region = value.into(), cx),
                cx,
            ),
        ))
        .child(setting_row(
            "skip-menus-bluray",
            t!("settings.skip_menus_bluray"),
            t!("settings.skip_menus_bluray_info"),
            switch(
                "skip-menus-bluray-switch",
                config.player.skip_menus_bluray,
                |view, on, cx| view.set_skip_menus_bluray(on, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "skip-menus-uhd",
            t!("settings.skip_menus_uhd"),
            t!("settings.skip_menus_uhd_info"),
            switch(
                "skip-menus-uhd-switch",
                config.player.skip_menus_uhd,
                |view, on, cx| view.set_skip_menus_uhd(on, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "skip-menus-dvd",
            t!("settings.skip_menus_dvd"),
            t!("settings.skip_menus_dvd_info"),
            switch(
                "skip-menus-dvd-switch",
                config.player.skip_menus_dvd,
                |view, on, cx| view.set_skip_menus_dvd(on, cx),
                cx,
            ),
        ))
        // Decryption keys: what makes discs playable.
        .child(section_heading(t!("settings.decryption")))
        .child(setting_row(
            "unlock-drive",
            t!("settings.unlock_drive"),
            t!("settings.unlock_drive_info"),
            select(
                UNLOCK_DRIVE,
                &UnlockDrive::ALL.map(|v| (unlock_drive_label(v), v)),
                config.player.unlock_drive,
                open_select == Some(UNLOCK_DRIVE),
                |view, value, cx| view.update_config(|c| c.player.unlock_drive = value, cx),
                cx,
            ),
        ))
        .child(decryption::keys_page(config, keys_state, cx))
}

/// Shown name of a "Restart playback" choice.
fn unlock_drive_label(value: UnlockDrive) -> Cow<'static, str> {
    match value {
        UnlockDrive::Never => t!("settings.restart.never"),
        UnlockDrive::Ask => t!("settings.restart.ask"),
        UnlockDrive::Always => t!("settings.restart.always"),
    }
}

fn play_on_insert_label(value: PlayOnInsert) -> Cow<'static, str> {
    match value {
        PlayOnInsert::Never => t!("settings.restart.never"),
        PlayOnInsert::Ask => t!("settings.restart.ask"),
        PlayOnInsert::Always => t!("settings.restart.always"),
    }
}

fn while_playing_label(value: WhilePlaying) -> Cow<'static, str> {
    match value {
        WhilePlaying::Play => t!("settings.while_playing.play"),
        WhilePlaying::Queue => t!("settings.while_playing.queue"),
        WhilePlaying::Ask => t!("settings.while_playing.ask"),
        WhilePlaying::Ignore => t!("settings.while_playing.ignore"),
    }
}

fn skip_intros_label(value: SkipIntros) -> Cow<'static, str> {
    match value {
        SkipIntros::Off => t!("settings.skip_intros.off"),
        SkipIntros::Button => t!("settings.skip_intros.button"),
        SkipIntros::Auto => t!("settings.skip_intros.auto"),
    }
}

fn restart_label(value: RestartPlayback) -> Cow<'static, str> {
    match value {
        RestartPlayback::Always => t!("settings.restart.always"),
        RestartPlayback::Ask => t!("settings.restart.ask"),
        RestartPlayback::Never => t!("settings.restart.never"),
    }
}
