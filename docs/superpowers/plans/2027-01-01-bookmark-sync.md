# Rust bookmark sync

1. Use Google's desktop OAuth flow with the system browser, a loopback callback, state and PKCE. A Cloudflare Worker exchanges the code and issues a revocable sync session.
2. Store one versioned bookmark tree per Google account in D1. Use conditional writes so stale clients cannot overwrite a newer tree.
3. Merge the first connection, sync periodically and preserve both copies on later conflicts. Provide an explicit merge command to resolve conflicts.
4. Verify offline edits, stale writes and invalid data locally. Configure a Google desktop OAuth client and the Worker endpoint for live testing.
