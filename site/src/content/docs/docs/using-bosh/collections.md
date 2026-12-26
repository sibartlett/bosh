---
title: Create and manage collections
description: Give everyone a row of movies they haven’t started, or pick the titles for a family movie night.
sidebar:
  order: 4.5
---

Only the server owner and other administrators can create and manage
collections. Each collection belongs to one library. Anyone with access
to that library can [browse its collections](/docs/using-bosh/lists-and-playlists/#browse-a-collection)
within their viewing limits.

If you’re in **TV mode**, select your profile picture and choose
**Exit TV mode** to see the collection’s **More** menu and **Arrange
Home’s rows**.

## Pick titles by hand

For a manual collection, you choose the titles and their order. These
examples use a movie library called **Movies**.

1. Open **Movies**. On a phone, open **Libraries** first. Choose
   **Collections → New collection**.
2. Name it _Weekend picks_, select **Titles you choose** and
   choose **Make the collection**. It starts out empty.
3. Open a movie from **Movies** and choose **More → Add to a collection**.
   Select _Weekend picks_. Repeat for a second movie.

   If _Weekend picks_ is missing, check the library name at the top of
   the movie’s page. For a movie in several libraries, Bosh offers
   collections from the first one in the server’s library order.
   Try a movie that’s only in **Movies**.

4. Go back to **Movies → Collections → Weekend picks**. Choose
   **More → Change the order**. Drag a movie or use the arrows to move it.
   **Remove** takes it out of the collection. Changes save as you go.
   Choose **Done** when you finish.

[Open Movies → Collections in the demo](/demo/libraries/movies/collections).
As Alex, you can browse _Open Movies_, make _Weekend picks_ and
[show it as a row](#show-and-arrange-rows). **Reset demo** undoes your
changes.

## Make a smart collection

A smart collection updates itself. For example, _New to you_ shows
movies added in the last 30 days that the person browsing hasn’t started.
Use an administrator profile on a development build of Bosh for this
example. The demo can’t run or preview smart rules.

If you use single sign-on and want to preview another profile’s results,
open **Settings → Users** before you start. Confirm it’s you if asked.
Signing in again through your provider takes you away from the editor
and can discard an unsaved rule.

1. Open **Movies → Collections → New collection**. Enter _New to you_
   and make sure **Whatever a rule finds** is selected.
2. Leave **It lists** set to **Movies** and **Titles that match** set
   to **All** so both conditions must apply.
3. Choose **Add a condition**. Select **Date added → is in the last**,
   enter **30** and choose **days**.
4. Choose **Add a condition** again. Select **Watch state → is → Unwatched**.
   A movie that’s **In progress** drops out for that profile.
5. Under **In order of**, choose **Newest added first**. Check the count
   and posters under **What it finds**. On a phone, scroll past the form
   to see the preview.
6. To check another profile, open **See it as**. If asked, confirm
   it’s you using one of the options shown, such as **Use a passkey**.
   Choose the profile to see its count and posters. Your choice applies
   only to the preview.
7. Choose **Make the collection**. To adjust it later, open _New to you_,
   choose **More → Edit the rule**, make your changes and choose **Save**.

**See it as** appears for administrators when a condition depends on the
viewer. If Alex starts a movie, it can still appear for Maya if she
hasn’t started it and her [viewing limits](/docs/managing-your-household/viewing-limits/#check-a-title)
allow it. If her limits hide every movie from the last 30 days,
she won’t see the collection. If she’s watched all the recent movies
she’s allowed to see, she can still open the empty collection.

A rule can use another collection, but only one with **Titles you choose**.
While a smart collection or playlist uses yours, you can’t switch it to
**Whatever a rule finds**, as the other list would end up empty. Make a new
smart collection instead.

You can still delete yours. The question before deleting names up to three of
the smart collections and your own smart playlists that use it, and counts the
rest. It also says how many of other people’s playlists do. Without it, those lists may find other titles or none. To
fix one, open it, choose **More → Edit the rule** and change or remove the
condition.

<span id="check-why-a-movie-is-missing"></span>

## Check Date added when a movie is missing

For both filtering and sorting, **Date added** uses the date recorded
in this collection’s library. If a movie came to **Movies** last year
and to **Movies 4K** yesterday, it won’t appear in _New to you_ in
**Movies**.

If you [moved from Plex](/docs/getting-started/move-from-plex/#check-the-result),
Bosh keeps Plex’s **Date added** when it’s earlier. A movie you added
to Plex last year won’t appear in _New to you_ even if you imported it
today.

For a show, Bosh uses the most recently added episode you can see. A movie you’ve
requested has no date until a copy arrives.

If the preview is empty, try a longer period. If you’re checking
another profile, switch back to your own name to compare.

## Check conditions about files and release dates

**Resolution**, **HDR**, **Edition**, **Run time**, **Audio language** and
**Subtitle language** look only at the files in this collection’s library.
If you have a movie in 1080p in **Movies** and in 4K in **Movies 4K**,
a collection in **Movies** treats it as 1080p. Sorting by run time uses the
same files.

A show takes these from its episodes, except **Run time**. If one episode is
an extended edition, **Edition → contains → extended** finds the show.

A movie with no file yet, such as one you’ve requested, has no resolution
to compare. **Resolution → is not → 4K** leaves it out, and so do the
matching choices for **HDR**, **Edition** and languages.

**Release date → is in the last** finds movies that are already out,
including today’s. **isn’t in the last** finds those released before then.
A movie that comes out next year is in neither, and nor is one with no
release date.

For shows, **Release date** is the day the show first aired. Two more
conditions look at the episodes you have:

- **Any episode’s release date** finds a show if one of its episodes fits.
  Use **is in the last → 7 days** for shows with a new episode this week.
- **Latest episode’s release date** looks at the newest episode that’s
  out, specials included. Use **isn’t in the last → 2 years** for shows
  that have gone quiet.

A show with no dated episode is in neither. To put shows with new episodes
first, choose **Newest episode first** under **In order of**.

## If the server can’t read a rule

If the page of a smart collection or playlist says **This version of the
server can’t read this rule**, a different version of Bosh wrote the rule.
The collection or playlist stays empty, and only administrators can see
such a collection. Bosh
keeps the rule, so it works again once
[you update the server](/docs/managing-your-server/updates/) to a version
that can read it.

To use it without updating, choose **Give it a new rule**, build one and
choose **Save**. The new rule replaces the old one. Until you do, you can
rename it and Bosh leaves the old rule alone. You can’t switch it to
**Titles you choose** before you give it a new rule.

## Show and arrange rows

1. As an administrator, open a collection and choose **More**. Under
   **Show as a row on**, look at **Home** and **Movies home**. A row
   number means the collection is already there. Selecting it again
   removes the row for everyone.
2. Choose a page marked **Not a row**. If both pages say **Not a row**,
   you can reopen **More** to add the second row. You can also check
   both boxes when you create the collection.
3. On **Home**, scroll to the bottom and choose **Arrange Home’s rows**.
   For the library’s home, open **Movies → Recommended** and choose
   **Arrange this library’s rows** at the bottom.
4. You need at least two collection rows on the same page to change
   their order. In the demo, use **Add a row** to add _Open Movies_
   alongside _Weekend picks_.
5. Use the arrows to move a row and look for **Saved**. Choose **Take off**
   to remove the row and keep the collection, or **Add a row** to put it back.

Each page has its own row order, shared by everyone. Locked rows such as
**Continue Watching** stay in place. Each collection row shows up to 30
titles the profile can watch. An empty row disappears for that profile.
On Home, collections you give the same name in different libraries share
one row.

## Browse a box set

For a film series, open **Movies → Box sets**. Bosh groups films in
release order using The Movie Database (TMDB). A series appears here
when you can see at least two of its films in the library. You can’t
add films to a box set by hand or show it as a row.

[Open Box sets in the demo](/demo/libraries/movies/box-sets) and choose
_Open Worlds Collection_ to see the films in order.

## Make a personal smart playlist

Any profile can make a smart playlist. Only you can see yours.
Use a development build of Bosh for these steps. In the demo, you can
only [make a playlist by hand](/docs/using-bosh/lists-and-playlists/#make-a-playlist).

1. Open **Playlists → New playlist**. On a phone, look under **Libraries**.
2. Enter a name and choose **Whatever a rule finds**. Try the two
   conditions from [_New to you_](#make-a-smart-collection).
3. Check **What it finds** and choose **Make the playlist**. Open
   **Playlists** to find it again.

A smart playlist looks across the libraries your profile can see.
**Date added** uses the latest arrival across those libraries. So a
movie added to **Movies** last year and **Movies 4K** yesterday counts
as new if you have access to **Movies 4K**. It counts as 4K too, as
conditions about files look at every copy you can see.

To keep a playlist to one library, choose **Add a condition**, then
**Library → is**, and pick the library. With **All** selected, the other
conditions then look only at the dates and files in that library.
Only libraries you can see are listed. If one is deleted, or you lose
access to it, the playlist finds nothing there.
