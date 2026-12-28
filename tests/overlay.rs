use video_hub::platform::overlay::on_screen;

#[test]
fn a_small_window_is_always_brought_back_to_a_screen() {
    let size = (284, 40);
    // The main screen always starts at 0, 0.
    assert_eq!(on_screen((100, 60), size), (100, 60));
    for far in [(-90_000, 10), (90_000, 10), (10, -90_000), (10, 90_000)] {
        let back = on_screen(far, size);
        assert_ne!(back, far);
        assert_eq!(on_screen(back, size), back);
    }
}
