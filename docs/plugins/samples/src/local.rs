use hexa_plugin_sdk::{local, ui};

fn show_cpu() -> Result<(), String> {
    let pc = local::stats()?;
    let memory = pc.mem_used * 100 / pc.mem_total.max(1);
    let text = format!("CPU {:.0}% · RAM {memory}%", pc.cpu_percent);
    ui::status(0, &text, None)
}
