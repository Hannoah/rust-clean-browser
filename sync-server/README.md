# Rust Clean Browser bookmark sync

Each installation keeps a local bookmark tree. A Google identity links installations to
one tree in D1. The Worker receives only bookmark folders, titles and URLs. Anyone with
administrative access to the database can read that data. Google access tokens are used
for the sign-in exchange and are not stored.

## Set up the service

1. Create a Google OAuth client of type **Desktop app**. Configure the consent screen and
   add the accounts that can sign in while the app is in testing.
2. From this folder, run `npx wrangler d1 create rust-clean-browser-sync` and put the database
   ID in `wrangler.toml`. Then run `npx wrangler d1 execute rust-clean-browser-sync --remote --file schema.sql`.
3. Set `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET` with `npx wrangler secret put VARIABLE`,
   entering their values at the prompt. Run `npx wrangler deploy`.
4. Set `RCB_BOOKMARK_SYNC_URL` to the deployed HTTPS origin when launching a development
   build. For a GitHub release, add the origin as the repository Actions variable
   `RCB_BOOKMARK_SYNC_URL` before building. Do not commit OAuth credentials.

In Rust Clean Browser, open the command palette and select **Sign in to bookmark sync**.
Sign in with the same Google account on each device. The first sync merges the local and
remote copies. The app checks for changes about every 45 seconds while open and offers
**Sync bookmarks now**.

When both devices change the same root, sync pauses if it cannot tell which edits to keep.
Use **Merge bookmarks** to keep entries still present in either copy. This may restore a
bookmark removed on only one device. Sign-out retains local bookmarks. Each local profile
stays linked to its first Google account, so signing out and choosing a different Google
account cannot silently upload the previous account's bookmarks.

## Tests

`cargo test --locked bookmark_sync` checks client merge and conflict decisions.
`node --test sync-server/worker.test.mjs` from the repository root checks the Worker
against SQLite, including account isolation, deletion, stale writes and session revocation.
A live end-to-end test requires the deployed service and a Google test account.
