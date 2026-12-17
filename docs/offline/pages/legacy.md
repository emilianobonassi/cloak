# Import earlier Cloak chats

Choose the instructions that match your copy of Cloak. Keep the original installation and its files until you have reopened the conversations you need. **Local only** is enough to review existing chats.

## If you see Import Legacy Chats {#encrypted-history}

Open [Local → Backup & Restore](cloak://local/archive). Find **Legacy Chat History**. This option reads the older installation on this device.

1. Leave **Legacy Store Format** on **Auto-detect**, or choose the source format. A Mac uses a folder of `.conversation` files. Windows and Linux use `chat-history.sqlite3`.
2. Check the folder shown under the source field. If it points to a different account or installation, choose the intended source folder before proceeding.
3. Select **Import Legacy Chats**. If the source is locked, return to the original account and check that the earlier app can open it. Keep the original files and keys intact.
4. Review the report. The number of items found can differ from the number added. Open the destination chats to check what actually arrived.

## If you see Import chats in Local {#choose-a-source}

Choose a file or folder in **Local → Import chats**. This option previews readable exports. A count from a locked database only tells you how many records were found.

- For a conversation export, choose the JSON file or a folder of conversations. If a file has been renamed, choose the file directly.
- For a NEAR AI trace, select the trace JSON or the **Traces** folder. A trace contains the sent messages and responses. It can omit drafts and use export times.
- For a training export, choose a ChatML or ShareGPT JSONL file, or a folder containing `train.jsonl` and `valid.jsonl`. Each row becomes a chat. These examples may include masked text or material from multiple sources. Original dates, files and drafts can be missing.

If the earlier Mac app offers **Export Training Trace**, choose a conversation with a reply, select **ChatML** or **ShareGPT**, leave unrelated sources out and export to a folder you control. Review the resulting text before importing it.

## Choose what to keep {#choose-what-to-keep}

Where **Preview** is available, check the draft, message order and attachments. **Skipped** lists items the importer could not use. Search and filters can hide selected rows. Use **Clear selection** to start again and check the total on **Import** before saving.

A **Changed** label means versions share an original ID. Compare them before choosing **Keep both**. If you paused a selective import, choose the same export after reopening Cloak. Clearing saved progress leaves previously imported conversations in place.

## Check the result {#continue-later}

Quit and reopen the destination. Find a conversation you recognize. Compare the first and last replies, a draft, and any important attachments with the original. Check a conversation that continued from another chat, too. A file name in old messages does not grant access to that file.

If anything is missing, keep the source and review the skipped or locked items. Avoid importing the same folder repeatedly to fix a missing file. A new copy can differ from one you have already edited.

Review [General settings](cloak://settings/preferences) to see whether new chats will be saved. Check the status of imported chats separately. For more about drafts and project changes, see [Work with Cloak on this device](/docs/cloak/desktop-workflow).
