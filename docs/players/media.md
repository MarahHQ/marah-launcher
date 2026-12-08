# Videos

This page is for players. It covers Media mode: the videos of public Telegram channels, beside
your games.

Only watch and download content you are allowed to get.

## Add a channel

1. Open **Emulators**, then **Telegram Channels**.
2. Under **Channels**, choose **Add** and type the channel: `telegram`, `@telegram` or
   `https://t.me/telegram`. Each channel shows as a chip. Choose a chip's ✕ to remove it.
   To give a channel a name of your own, type it after the channel: `@disney_misr Disney Misr`.
   The Media Catalog's chip shows that name, even while the channel can't be read.
3. Leave **Follow links** on to also list the videos of the other public channels that your
   channels link to, each with a chip of its own. Invite links to private channels are left out.

Signed out, the plugin reads public channels only. To add a private channel, first sign in
(see below). Then type its invite link, such as `t.me/+AbCdEfGh123`, or a link to one of its
posts, such as `t.me/c/1234567890/5`. Your account must be in that channel: the plugin joins none.

The first read of a large channel takes a few minutes: the plugin reads it back to its first
post, a part at a time. After that it reads only the new posts, about once an hour.

To read every channel now, choose **Refresh** at the far end of the Media Catalog's bar. Next
to it, the bar says how far the reads got, such as "Reading channel 3 of 12…", and after that
when a channel was last read. A channel read to its first post costs one page. When Telegram
asks the plugin to wait, the bar says until when, and the reads start once the wait is over.

## Sign in to Telegram

Without a sign-in, the plugin reads each channel's public web page. Some channels hide it. To
read those, and private channels you joined, sign in to your Telegram account:

1. Open <https://my.telegram.org>, sign in with your phone number, and choose **API
   development tools**. Make an app: any name works. It is free.
2. In the launcher, open **Emulators**, then **Telegram Channels**. Fill in **App ID** and **App
   hash** from that page. The App hash shows as dots: keep it secret.
3. Under **Telegram account**, choose **Sign in**. A popup shows a QR code. On your phone, open
   Telegram, then **Settings**, **Devices**, **Link Desktop Device**, and scan it. Telegram
   changes the code about every 30 seconds, and the popup always shows the newest one. The popup
   closes by itself after 5 minutes.
4. Or choose **Use phone number instead**: type your number with its country code, then the
   code Telegram sends to your Telegram app, then your 2-step password if you have one. A code
   works for a few minutes only. When the popup says the code has expired, choose **Send a new
   code**: Telegram sends another one to the same number. **Send a new code** also helps when no
   code came. When Telegram asks for a payment to send a code to your number, sign in with the
   QR code instead.

The block then shows your name, and channels are read through your account: also those that
hide their web page. Videos download through your account too, and so do their thumbnails.
The launcher keeps the sign-in in a file only your user account can read, and backups leave it
out: you sign in once. **Sign out** removes it. The launcher keeps your phone number, the code
and the password nowhere.

The sign-in is the one way the launcher talks to Telegram outside the web: it connects to Telegram's
servers directly, as the Telegram apps do.

## The Media Catalog

Once a channel is set, the top bar shows **Media**, a clapperboard icon. Choose it to open the
Media Library. Media mode keeps the same top bar as the games, with two changes:

- **Search** opens this page, the Media Catalog. Back returns to the Media Library.
- In the clapperboard's place, **Games**, a gamepad icon, goes back to the games.

Up from the chips moves to the top bar, and Down comes back.

- The Media Catalog lists the videos of every channel, newest first. Each card shows a picture,
  the length, the title, the channel and the date. The picture is the poster the channel posted
  with the video when there is one. Else the card shows the poster its title finds: a series'
  from TVmaze, or a film's from Wikipedia, as in [Posters](#posters). Else the card shows the
  theme's cover with the title on it. A frame of the video never shows: it is often black, an ad
  or a menu screen.
- A title made from a file name, with dots or underscores between its words, shows with spaces
  in their place, in both Media pages. Dots in initials and short numbers stay, as in "E.T."
  or "5.1". A title or a channel name in Arabic keeps its words in order next to English words,
  in the cards, the Media Hub, the player and the messages.
- The chips at the top show one channel's videos. **All** shows every channel's.
- Press Enter on a card to open its [Media Hub](#the-media-hub), with **Download** ready. While
  it downloads, the card says **Downloading…**, and Downloads shows it as it shows a game: its
  speed and time left, and Pause, Resume and Cancel. When it is in, the card says **Saved**, and
  its Media Hub shows **Play**. On Downloads, **Open in Media Library** opens it, and **Remove**
  takes a finished or cancelled download off the list.
- With a mouse, point at a card: **Download** shows on its cover. Click it to download the video
  without opening its Media Hub. The card that the keys are on shows it too.
- With **Download only through a VPN** on in Settings, a video downloads only while your VPN is
  connected, as a game does. When the VPN drops, the download pauses, and it goes on once the
  VPN is back.
- A card marked **In Telegram only** has no file to download: its Media Hub offers **Open post**,
  which opens the post in your browser.
- Press □ (or P) on a card to play it now, before it is downloaded: **Play now**. The video
  plays in the launcher's window as it comes. It needs libmpv, and a card marked **In Telegram
  only** can't play. With **Download only through a VPN** on, it starts only while
  your VPN is connected. You can download it at the same time.
- While a video plays now, the player has **Download**: press Options (☰) or D. The button
  then says how far the download is, "Saving 45%", and "Saved" once it is in. The video plays on.
- More cards show as you move down.

### Search, sort and quality

Both Media pages have a bar under the chips, as the games' Library has.

- **Search** finds videos by title with the same scoring as the games' search. It looks at every
  video of the page, not only the cards on screen. Type a letter on the grid to start a search.
  On the Media Catalog, P plays the card now, so a search for a P word starts from the bar.
  Over the keyboard, the best matches show while you type, and your last searches show while the
  box is empty. The games keep their own last searches.
- **Sort** orders the cards. The Media Catalog sorts by **Newest**, **Title**, **Length** or
  **Size**. The Media Library sorts by **Title**, **Newest**, **Recently watched**, **Length** or
  **Size**.
- **Quality** shows only the videos of one quality: 4K, 2K, Full HD, HD or SD. Only the
  qualities your videos have show. The Default theme shows them in a list under the bar's
  quality button, and the Classic theme as a row of chips under the bar.

The launcher keeps your search, sort and quality for each page until it closes, as it does for
the games.

## Where videos are saved

Each video goes into a folder of its own in your videos folder: a folder named after the
launcher in `~/Videos`, or in `~/Movies` on a Mac. Change it on the Telegram Channels page, under **Videos folder**. The
folder holds the video, its cover in `launcher_art/`, and `launcher_media.json`, the card file
with its title, caption and the post it came from. A video downloads once. A download that
stops when you close the launcher goes on at the next start.

## The Media Library

The **Media Library** shows the videos in your videos folder. Groups come
first, then the videos, by title unless you choose another sort. The chips show **All**, **Continue watching** (the videos
you stopped part way), your **Favorites**, or only the **Groups**. **Continue watching** shows
only while there is such a video.

A search on the Media Library finds videos inside groups too. A group whose title matches shows
as a card. In a group, a search looks at that group's videos only. With a quality chosen, a group
shows when one of its videos has that quality.

When a video plays, its card file keeps the time, for **Recently watched**. **Newest** uses the
date of the post a video came from, or else the date of the file.

- Press Enter on a video to open its [Media Hub](#the-media-hub), with **Play** ready. For a
  video you stopped part way, its card shows a line of how far you got.
- With a mouse, point at a video's card: **Play** shows on its cover, or **Resume** for a video
  you stopped part way. Click it to play the video at once.
- Press Enter on a group to open it. Back returns to the Media Library, where you left it, on
  the group's card.
- Press L2 or R2 (Page Up or Page Down) to move three rows at a time. It works on the Media
  Catalog too.
- When you leave the Media Library and open it again, it starts at its top. The same is true
  of the Media Catalog.
- Press Options (☰, or the Menu key) on a card for its menu:
  - **Resume from 12:05** or **Play**, and **Play from the start** for a video you stopped part
    way.
  - **Add to Favorites** or **Remove from Favorites**.
  - **Add to group**: pick a group, or **New group** and type its title. **Remove from group**
    moves the video back out.
  - **Edit card**: change the title, or choose a cover or a background picture (PNG, JPEG or
    WebP) in the folder browser.
  - **Open folder** opens the video's or the group's folder in your file manager. A video
    file you put loose in the videos folder opens that folder. It doesn't show while the
    launcher fills the whole screen.
  - **Delete group** asks what to do with its videos. **Keep the videos** moves them out to the
    Media Library first. **Delete the videos too** deletes them from your videos folder, as
    **Delete video** does. **Not now** is ready. An empty group asks only to delete it.
  - **Delete video** deletes the video's file from your videos folder, with its card and its
    pictures. It asks first, and **Not now** is ready. A file you put in its folder stays. It
    can't delete a video while it plays.

To manage all your groups in one place, choose the **Manage groups** chip after the Library's
chips. It lists every group with its number of videos:

- **New group** makes an empty group. Type its title, then press Enter.
- Press Enter on a group, or click it, to open it.
- Each group has three buttons: **Rename**, **Open folder** and **Delete**. Press Right and Left
  to move to them. Delete asks first, as the card's menu does.
- Press ○ (Escape), or click outside the list, to close it.

A group is a folder, and each of its videos is a folder in it. The title you type goes into the
card file only: the folder keeps its name.

### Posters

A video or a group with no cover gets its poster, and a background when it has one. The
launcher cleans the title first. It removes tags such as 1080p or WEB-DL, words a channel adds
such as "فيلم", "مدبلج" or "بدون ترجمة", and episode markers such as "Episode 12", "S01E02" or
"الحلقة 5". A title in both Arabic and English letters keeps its English part.

- An episode or a group is a series. The launcher asks [TVmaze](https://www.tvmaze.com) for it.
  For an Arabic title, it asks Wikidata first which series the title names. A year in the title
  must fit the years the series ran.
- Another title is a film first. The launcher asks Wikidata which film the title names, then
  takes the poster from the film's article on English Wikipedia. For an Arabic title that
  Wikidata doesn't know, it also searches Arabic Wikipedia's articles. The name must be the
  film's own, or the part of it before a colon, with the same numbers: "Despicable Me" never
  gets the poster of "Despicable Me 3". A year in the title must match the film's year, give or
  take one. When no film matches, the launcher asks TVmaze for a series of the same name.

A weak match is no match: a wrong poster is worse than the theme's cover. A film whose own name
is the title comes before one that only has it as another name. With no year in the title, two
films of the same name give no poster.

The search runs in the background, about one request a second. A film takes five to eight
requests. The
card file keeps the match, or that there was none, so a card is looked up once. A card with no
match from before films had posters is looked up once more. When the network fails, nothing is
kept, and the next start tries again. A video file you put loose in the videos folder is not
looked up. A cover you chose is never replaced. The series data is from TVmaze, under CC BY-SA.
Film posters are from Wikipedia, where most are non-free pictures. The credits are at the end
of Settings.

Video files you copy into the videos folder show too, titled with the file's name. Put each one
loose in the folder, or alone in a folder of its own. A folder that holds two or more videos and
no card file shows nothing. The first change you make to such a video gives it its card file,
and a loose file moves into a folder of its own then. The Media Library reads the folder again
every few seconds while it shows.

## The Media Hub

The Media Hub is the page of one video, as the Game Hub is the page of one game. It shows the
video's cover and its background picture, its title, and what is known of it: its length, its
quality, its size, its channel and the date it was posted. The post's text, or the card's
description, is under the buttons: Down and Up scroll it. With no picture of its own, the video
shows the theme's cover and the theme's Media picture behind it.

Left and Right move along the buttons, and Enter picks one. The first button is ready when the
page opens.

For a video of the Media Library:

- **Play**, or **Resume from 12:05** and **Play from the start** for a video you stopped part way.
- **Add to Favorites** or **Remove from Favorites**.
- **Options**, or Options (☰, or the Menu key): the card's menu, as on the Media Library.

For a video of the Media Catalog:

- **Download**. While it downloads, the button says **Downloading…**, and Enter opens
  Downloads. Once it is saved, **Play** and, for a video you stopped part way, **Play from the
  start** take its place.
- **Open post** opens the post in your browser.

Back returns to the page you came from, on the same card.

## The player

The video plays over the whole window. Its controls hide after a few seconds; any key shows
them again. While it plays, the screen doesn't sleep; paused or closed, it can sleep again.

| Controller | Keyboard | Does |
|---|---|---|
| ✕ | Enter or Space | Pause, or go on. |
| ⮜ ⮞ | ← → | 10 seconds back, or on. |
| L1 R1 | Shift+Tab, Tab | A minute back, or on. |
| ⮝ ⮟ | ↑ ↓ | The volume up, or down. |
| □ | A | The next audio track, when the video has more than one. |
| △ | S | The next subtitles, then none. |
| ○ | Esc | Close. |

The card file keeps where you stopped (`position`, in seconds). The first 5 seconds keep no
place, and a stop in the last 15 seconds or the last 5% counts as watched: the video starts from
the start next time. In a group, the next video by title plays when one ends, from its own
place. A loose file the launcher plays gets its folder and card only when you close it.

A video you play now from the Media Catalog has no card: the launcher keeps where you stopped
in its own settings, by the same rules, and plays it from there next time. When its download
ends, that place moves to its new card in the Media Library, and Resume starts there. If the
video still plays when the download ends, it plays on, and the place where you stop goes to the
card.

### How Play now works

The launcher serves the video to its player on your computer only: a small web server on
`127.0.0.1`, at a port the system picks, at an address with a random token in it. The server
answers only that address, sends only that one video, and stops when you close the player or
play another video. The bytes come from the channel's plugin: from Telegram a piece at a time
when you are signed in, with a few pieces read ahead, or from the video's web address. The
address must be on a host the plugin may reach. A video whose size the plugin doesn't know
can't play now: download it.

A video that plays now and downloads at the same time comes from Telegram once. The download
writes its file in order, from the start, and the player reads the part the download already
wrote from your disk. Only the bytes past that part come from the plugin. Once the download
ends, the player reads only the saved file.

The player is libmpv, as for trailers: the tarball, the AppImage, the macOS app and the Windows
packages bundle it, and the deb, rpm and Arch packages use the system's. Without libmpv, Enter opens the video in your system's video player, and the
card keeps no place.

## Modes

The launcher keeps the mode you were in. When you close it in Media mode, the next start opens
the Media Catalog.
