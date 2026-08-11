# System context

```mermaid
flowchart LR
    User["Windows user"] --> Source["Source application"]
    Source --> Clipboard["Windows clipboard"]
    Clipboard --> PG["PrivacyGuard"]
    PG --> Clipboard
    Clipboard --> Target["Target application"]
    User --> PG
```

PrivacyGuard runs with the user's privileges. Windows, source applications and target applications
are outside its trust boundary. Clipboard bytes and process metadata are untrusted inputs. There
are no remote systems or telemetry services.
