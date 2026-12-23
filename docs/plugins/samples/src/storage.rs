use hexa_plugin_sdk::{kv, storage};

fn count_up() -> Result<u32, String> {
    // `kv` stores text; `storage` takes any bytes.
    let count = kv::get_str("count").and_then(|c| c.parse().ok());
    let count = count.unwrap_or(0) + 1;
    kv::set_str("count", &count.to_string())?;
    Ok(count)
}

fn start_over() {
    storage::remove("count");
}
