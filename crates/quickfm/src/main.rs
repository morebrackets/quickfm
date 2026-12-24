mod app;
mod view;

use app::QuickFm;
use iced::Size;

fn main() -> iced::Result {
    iced::application(QuickFm::boot, QuickFm::update, QuickFm::view)
        .title(QuickFm::title)
        .theme(QuickFm::theme)
        .subscription(QuickFm::subscription)
        .window_size(Size::new(1120.0, 720.0))
        .run()
}
