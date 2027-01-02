//! Prints how many HID interfaces are attached and how long asking takes.
fn main() {
    #[cfg(windows)]
    for _ in 0..5 {
        let began = std::time::Instant::now();
        let list = freergb_storage_temp::attached_hid();
        println!("{} attached, {:?}", list.len(), began.elapsed());
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}
