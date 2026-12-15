# Your own app registration

KOneDrive signs in to Microsoft with its own app registration in Microsoft Entra. Some
organizations allow only apps their administrator approved, and then the sign-in fails. For such
an organization, make an app registration there, or ask the administrator to, and sign in with it.
Anyone may also use an app registration of their own instead of KOneDrive's.

It is made in the [Microsoft Entra admin center](https://entra.microsoft.com), in the four steps
below. Microsoft renames things on these pages from time to time: if a name here is missing, look
for the nearest one.

## 1. Register the app

**Entra ID → App registrations → New registration**.

- **Name**: anything, such as `KOneDrive`.
- **Supported account types**: who may sign in with it. It decides what to type into
  **Directory (tenant) ID** in KOneDrive in step 4:

  | Supported account types | Directory (tenant) ID in KOneDrive |
  |---|---|
  | Single tenant only | the **Directory (tenant) ID** from the registration's **Overview**, or the organization's domain, such as `contoso.onmicrosoft.com` |
  | Multiple Entra ID tenants | `organizations` |
  | Any Entra ID Tenant + Personal Microsoft accounts | nothing |
  | Personal accounts only | `consumers` |

Choose **Register**.

## 2. Authentication

On the registration, under **Manage**, choose **Authentication**.

- **Add Redirect URI** (on some pages **Add a platform**), choose **Mobile and desktop
  applications**, and add the custom redirect URI `http://localhost`, with no port: KOneDrive
  takes a different port each time, and Microsoft accepts any port for `localhost`. Not under
  **Web**: there the sign-in fails.
- **Allow public client flows**: **Yes**. Only a sign-in with a code on another device
  (`--device-code`) needs it.
- No client secret and no certificate.

Choose **Save**.

## 3. API permissions

**API permissions → Add a permission → Microsoft Graph → Delegated permissions**. Select
`Files.Read`, `Files.ReadWrite`, `User.Read` and `offline_access`, and choose **Add permissions**.

If people in the organization may not consent to apps themselves, the administrator chooses
**Grant admin consent for** the organization.

## 4. Sign in with it

Copy the **Application (client) ID** from the registration's **Overview**. In KOneDrive:

- for a new account, choose **Add Account with Own Application…** in the menu of **Add Account**,
  or **Sign In with Own Application…** when there is no account yet;
- for an account you have, choose **Change…** beside **App registration** on its
  **Account Settings**, and sign in again. Its folder and its files stay as they are.

Fill in **Application (client) ID**, and **Directory (tenant) ID** as step 1 says. From the
command line, it is `konedrivectl account add --client-id` and
`konedrivectl account app-registration` ([command-line.md](command-line.md)).

## If the sign-in fails

Microsoft shows an error with a code instead of its sign-in page, or KOneDrive says it:

| Code | What is wrong | Where to fix it |
|---|---|---|
| AADSTS500113 | The registration has no redirect URI. | Step 2 |
| AADSTS50011 | `http://localhost` is missing under **Mobile and desktop applications**. | Step 2 |
| AADSTS7000218 | The redirect URI is under **Web**: move it to **Mobile and desktop applications**. | Step 2 |
| AADSTS70002, with `--device-code` | **Allow public client flows** is not **Yes**. | Step 2 |
| AADSTS700016 | The client ID is wrong, or the tenant is not the registration's. | Step 4 |
| AADSTS50194 | A registration for one organization needs its tenant. | Steps 1 and 4 |
| AADSTS9002331 | A registration for personal accounts only needs `consumers`. | Steps 1 and 4 |
| AADSTS90002 | The tenant is misspelt. | Step 4 |
