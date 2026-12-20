//! Desktop notifications (only for warnings and errors).

use std::process::Command;

pub fn send(title: &str, body: &str) {
    let mut cmd = Command::new("notify-send");
    cmd.args(["--app-name=Palique", "--urgency=normal", title, body]);
    crate::util::spawn_detached(cmd);
}

pub fn error(body: &str) {
    send("Palique", body);
}
