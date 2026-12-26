#![no_main]
use gondra::{postgres, schema};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(source) = std::str::from_utf8(data) {
        match schema::parse(source) {
            Ok(ir) => {
                assert_eq!(schema::parse(source).unwrap(), ir);
                let _ = ir.foreign_key_cycles();
                assert!(postgres::ddl(&ir).is_ok());
            }
            Err(message) => assert!(!message.is_empty()),
        }
    }
});
