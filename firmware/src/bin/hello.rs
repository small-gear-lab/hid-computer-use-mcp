#![no_std]
#![no_main]
// Temporary bring-up binary: lights the LCD backlight (GPIO38) so a running app can be seen,
// and prints over USB-Serial/JTAG.
use esp_hal::{
    delay::Delay,
    gpio::{Level, Output, OutputConfig},
    main,
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("PANIC: {info}");
    loop {}
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let mut bl = Output::new(p.GPIO38, Level::High, OutputConfig::default());
    esp_println::println!("hello: start");
    let d = Delay::new();
    let mut n = 0u32;
    loop {
        esp_println::println!("hello: tick {n}");
        n += 1;
        bl.toggle();
        d.delay_millis(500);
    }
}
