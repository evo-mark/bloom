//! Disc menus and framing: the video menu, titles, angles, aspect ratio, crop, the quick menu and the sidebar.

use super::*;

impl PlayerView {
    /// Does nothing if `at` isn't on the video.
    pub(super) fn open_video_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.source.is_none() || self.frame.to_frame(at).is_none() {
            return;
        }
        self.video_menu = Some(at);
        self.video_sub = VideoSub::None;
        self.quick_menu = None;
        // Ask for the titles now so they're ready when Titles is opened.
        if self.disc_titles.is_none() && !self.playing_file() {
            self.send(Command::ListTitles);
        }
        cx.notify();
    }

    /// Bypasses the menus; Top Menu brings them back.
    pub(in crate::ui) fn play_disc_title(&mut self, title: DiscTitle, cx: &mut Context<Self>) {
        self.send(Command::PlayDirect(title));
        // Leaving the menus clears what they were showing.
        self.nav.title = Some(title.number);
        self.nav.menu_active = false;
        self.nav.popup_available = false;
        self.nav.angle = None;
        for slot in &mut self.overlays {
            if let Some(old) = slot.take() {
                cx.drop_image(old.image, None);
            }
        }
        cx.notify();
    }

    /// `angle` is 0-based.
    pub(in crate::ui) fn select_angle(&mut self, angle: u32, cx: &mut Context<Self>) {
        if self.refused(Uo::AngleChange, cx) {
            return;
        }
        self.send(Command::SelectAngle(angle));
        self.nav.angle = Some(angle);
        cx.notify();
    }

    pub(in crate::ui) fn set_video_sub(&mut self, sub: VideoSub, cx: &mut Context<Self>) {
        if self.video_sub != sub {
            self.video_sub = sub;
            cx.notify();
        }
    }

    /// True for the Video submenu or any of its children.
    pub(in crate::ui) fn video_sub_open(&self) -> bool {
        self.video_sub.top() == VideoSub::Video
    }

    pub(in crate::ui) fn video_sub(&self) -> VideoSub {
        self.video_sub
    }

    pub(in crate::ui) fn set_aspect_ratio(&mut self, aspect: AspectRatio, cx: &mut Context<Self>) {
        self.aspect_ratio = aspect;
        // Bars are measured on the picture as shown, so measure again.
        self.auto_crop = AutoCrop::default();
        self.remember_framing();
        cx.notify();
    }

    pub(in crate::ui) fn set_crop_mode(&mut self, crop: CropMode, cx: &mut Context<Self>) {
        self.crop_mode = crop;
        if crop == CropMode::Auto {
            self.auto_crop = AutoCrop::default();
        }
        self.remember_framing();
        cx.notify();
    }

    /// Stored with the film's history entry for next time, and dropped when both are back to their
    /// defaults.
    pub(super) fn remember_framing(&mut self) {
        let Some(source) = self.source.clone() else {
            return;
        };
        let defaults =
            self.aspect_ratio == AspectRatio::default() && self.crop_mode == CropMode::default();
        let framing = (!defaults).then(|| SavedFraming {
            aspect: self.aspect_ratio.id().to_string(),
            crop: self.crop_mode.id().to_string(),
        });
        self.recent.set_framing(&source, framing);
        self.save_session();
    }

    pub(super) fn restore_framing(&mut self, source: &Path) {
        let Some(saved) = self.recent.entry(source).and_then(|e| e.framing.clone()) else {
            return;
        };
        tracing::info!(?saved, "restoring aspect ratio and crop");
        self.aspect_ratio = AspectRatio::from_id(&saved.aspect).unwrap_or_default();
        self.crop_mode = CropMode::from_id(&saved.crop).unwrap_or_default();
    }

    pub(in crate::ui) fn toggle_quick_menu(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = match self.quick_menu {
            Some(_) => None,
            None => Some(QuickMenu::default()),
        };
        self.video_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn close_quick_menu(&mut self, cx: &mut Context<Self>) {
        self.quick_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn set_quick_recent(&mut self, open: bool, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.quick_menu {
            if menu.recent_open != open {
                menu.recent_open = open;
                cx.notify();
            }
        }
    }

    pub(in crate::ui) fn close_video_menu(&mut self, cx: &mut Context<Self>) {
        self.video_menu = None;
        cx.notify();
    }

    pub(in crate::ui) fn top_menu(&mut self, cx: &mut Context<Self>) {
        if self.refused(Uo::MenuCall, cx) {
            return;
        }
        self.send(Command::TopMenu);
        cx.notify();
    }

    /// From a film, picking any section stops it, keeping its place so it can resume.
    pub(in crate::ui) fn select_sidebar(&mut self, item: SidebarItem, cx: &mut Context<Self>) {
        // Picking Music again from an artist page goes back to the grid or list.
        let back = item == SidebarItem::Music && self.sidebar_item == item;
        self.music_nav.close(back);
        if item == SidebarItem::Videos {
            // Picking Videos again from a show goes back to the shows.
            if self.sidebar_item == item {
                self.videos_show = None;
            }
            self.scan_videos(cx);
        }
        if item == SidebarItem::Playlists && self.sidebar_item == item {
            // Picking Playlists again from a playlist goes back to the list.
            self.playlist_open = None;
        }
        self.playlist_confirm_delete = false;
        // Coming back from a film opened from this page restores the page as it was.
        let returning = self.source.is_some() && item == self.sidebar_item;
        if item == SidebarItem::Recent && !returning {
            // A fresh visit opens the tab with the newest item.
            self.recent_tab = None;
            self.recent_confirm = false;
        }
        self.sidebar_item = item;
        if self.source.is_some() {
            self.save_session();
            self.reset(cx);
        }
        cx.notify();
    }
}
