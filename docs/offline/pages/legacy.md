# Import earlier Cloak chats

Open [Import chats](cloak://local/legacy) in Local and choose a file or folder on this device. Cloak reads the selection without changing it. Nothing enters your library until you choose **Import**.

## Choose a source

On **Mac**, choose readable conversation JSON or a conversation folder. The old app normally encrypts its `.conversation` files. If you still have the older app, open the menu on a conversation with a reply. Choose **Export Training Trace…**, choose **ChatML** or **ShareGPT**, leave other sources out and export to a folder you control. Select the folder here.

On **Windows or Linux**, choose a readable Cloak chat export in JSON. A copy of `chat-history.sqlite3` can show counts and the original saving preference. Close the old app before copying its database. The messages inside stay locked.

For **NEAR AI conversations**, choose a Cloak trace JSON file or the **Traces** folder. Traces contain sent text and answers. Their timestamps represent the export sequence. Unsent drafts are absent.

For **training exports**, choose a JSONL file or the folder with `train.jsonl` and `valid.jsonl`. Each ChatML or ShareGPT row becomes one chat. These rows can contain masked text or examples from other sources. Review them carefully. Original chat dates, identifiers, files and drafts are unavailable. Chat uses the import time.

Cloak accepts files up to 128 MiB each. Folder review looks for conversation and chat filenames, the two training files, and JSON named with conversation IDs. It also checks **Conversations** and **Traces** directly inside the selected folder. If you renamed an export, choose the file directly.

## Choose what to keep

Check **Skipped** for unreadable items. Use search and **Drafts** to find a conversation. Choose **Preview** to see the draft, earlier summary, attachment descriptions and individual replies where available. Expand **Draft & details** in a small window. Follow **View earlier chat** to a related conversation. In a long chat, enter a turn number or move between search matches.

New chats start selected. A filter hides other rows and keeps their selections. Use **Clear selection** to start fresh, or select only the new chats in the results. Check the number on **Import** before saving.

Cloak skips versions you have already imported, even if you edited your local copy. **Changed** means two versions share an original ID. Compare them in **Preview**. Include the versions you want or choose **Keep both** to keep a changed version alongside a local copy. For an unreadable local file, **Save copy** recovers the chat separately.

## Continue later

Cloak reopens each encrypted copy to check that it saved correctly. Choose **Pause** to stop. To resume after a restart, select the same export again. The progress list remembers selected chats without keeping the file location. **Clear progress** leaves saved chats in place.

Choose **Done** to see imported chats. Open one to continue in local **Ask**. Draft text stays unsent. Earlier file permissions, tools and cloud connections stay inactive. Attach a file yourself to use it again.

The original and current saving preferences appear separately. Even if [Save new chats](cloak://settings/general) is off, the chats you explicitly import stay saved on this device. The default for future chats stays the same.
