//! Snippets a fresh install starts with, grouped in packages. Seeded once:
//! deleting them does not bring them back.

/// (package, name, body)
pub(crate) const DEFAULT_SNIPPETS: &[(&str, &str, &str)] = &[
    ("Linux", "Disk space", "df -h"),
    (
        "Linux",
        "Largest folders",
        "du -h --max-depth=1 {{path}} | sort -hr | head -n 20",
    ),
    (
        "Linux",
        "Large files",
        "find {{path}} -type f -size +{{size}} -exec ls -lh {} \\;",
    ),
    ("Linux", "Memory", "free -h"),
    (
        "Linux",
        "Processes by memory",
        "ps aux --sort=-%mem | head -n 15",
    ),
    (
        "Linux",
        "Processes by CPU",
        "ps aux --sort=-%cpu | head -n 15",
    ),
    ("Linux", "Uptime and load", "uptime"),
    ("Linux", "System version", "uname -a && cat /etc/os-release"),
    ("Linux", "Listening ports", "sudo ss -tulpn"),
    ("Linux", "Service status", "systemctl status {{service}}"),
    (
        "Linux",
        "Restart a service",
        "sudo systemctl restart {{service}}",
    ),
    (
        "Linux",
        "Follow a service log",
        "journalctl -u {{service}} -f -n 100",
    ),
    ("Linux", "Follow a file", "tail -f -n 200 {{file}}"),
    (
        "Linux",
        "Update packages (apt)",
        "sudo apt update && sudo apt upgrade -y",
    ),
    ("Docker", "Running containers", "docker ps"),
    (
        "Docker",
        "Container log",
        "docker logs -f --tail 200 {{container}}",
    ),
    (
        "Docker",
        "Shell in a container",
        "docker exec -it {{container}} sh",
    ),
    (
        "Docker",
        "Restart a container",
        "docker restart {{container}}",
    ),
    ("Docker", "Compose up", "docker compose up -d"),
    ("Docker", "Disk used by Docker", "docker system df"),
];
