#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    rtklib2_fuzz::rtcm3_messages(data);
});
