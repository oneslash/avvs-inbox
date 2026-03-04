# AWS Message Center (Tauri 2)

Desktop application built with Tauri 2 + React + TypeScript to aggregate AWS account messaging from:

- AWS User Notifications
- AWS Health
- AWS Support case communications

## What this app does

- Uses local AWS profiles from `~/.aws/config` and `~/.aws/credentials`
- Supports AWS CLI IAM Identity Center login via `aws sso login --profile <name>`
- Validates profile identity with `sts:GetCallerIdentity`
- Caches normalized messages in an encrypted SQLCipher SQLite database
- Runs background sync every 15 minutes while the app is open
- Emits `sync:updated` events from Rust so the React UI refreshes without frontend polling

## Source behavior and caveats

- AWS Health and AWS Support APIs are called against `us-east-1` only (global endpoint behavior)
- User Notifications are called across configured notification regions
- Health and Support APIs may return `SubscriptionRequiredException` if the account does not have Business or Enterprise support plans
- Source failures are isolated: one source failing does not block the others

## Security model

- No AWS long-term secrets are stored in app data
- SQLCipher database key is generated once and stored in OS keychain (`keyring` crate)
- Tauri command surface is explicit and limited to defined commands in `src-tauri/src/commands.rs`
- `aws sso login` is executed with fixed command arguments (no shell interpolation)

## IAM policy (read-only baseline)

Attach this policy to the principal/profile used by the app where applicable:

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Sid": "StsIdentity",
      "Effect": "Allow",
      "Action": ["sts:GetCallerIdentity"],
      "Resource": "*"
    },
    {
      "Sid": "UserNotificationsRead",
      "Effect": "Allow",
      "Action": [
        "notifications:ListNotificationEvents",
        "notifications:GetNotificationEvent"
      ],
      "Resource": "*"
    },
    {
      "Sid": "AwsHealthRead",
      "Effect": "Allow",
      "Action": [
        "health:DescribeEvents",
        "health:DescribeEventDetails"
      ],
      "Resource": "*"
    },
    {
      "Sid": "AwsSupportRead",
      "Effect": "Allow",
      "Action": [
        "support:DescribeCases",
        "support:DescribeCommunications"
      ],
      "Resource": "*"
    }
  ]
}
```

## Development

### Prerequisites

- Rust stable 1.93.1+
- `cargo-tauri` 2.10.x
- Node.js 20+
- AWS CLI v2

### Install and run

```bash
pnpm install
pnpm tauri dev
```

### Build

```bash
pnpm run build
cargo check --manifest-path src-tauri/Cargo.toml
```

## Code structure

- `src/` React UI, filters, list/detail panes, and Tauri invoke client
- `src-tauri/src/auth.rs` profile discovery + SSO login + identity validation
- `src-tauri/src/store.rs` encrypted SQLite schema and persistence
- `src-tauri/src/sources/` source adapters for notifications, health, support
- `src-tauri/src/sync_engine.rs` orchestration, checkpointing, and background sync
- `src-tauri/src/commands.rs` public IPC command surface
