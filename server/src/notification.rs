use anyhow::Result;
use notify_rust::Notification;

pub async fn notify(summary: &str, body: &str) -> Result<()> {
    let mut message = Notification::new();
    message
        .summary(summary)
        .body(body)
        .icon("emacs")
        .appname("Emacs Reminder")
        .timeout(30000);
    #[cfg(all(unix, not(target_os = "macos")))]
    message.show_async().await?;
    #[cfg(any(not(unix), target_os = "macos"))]
    message.show()?;
    Ok(())
}
