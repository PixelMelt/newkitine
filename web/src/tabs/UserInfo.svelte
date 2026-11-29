<script>
  import {
    userInfos, interests, openSearch, profileRequests, requestProfile, dropProfileRequest,
  } from '../lib/stores.js';
  import { route, go, forget, openUserInfo, noAutofill } from '../lib/ui.js';
  import { post, del } from '../lib/api.js';
  import { act } from '../lib/act.js';
  import { formatSpeed, formatCount, segments, plural } from '../lib/format.js';
  import { onEnter } from '../lib/keys.js';
  import { openMenu, openMenuAt } from '../lib/menu.js';
  import { userMenu } from '../lib/usermenu.js';
  import { compareNames } from '../lib/sort.js';
  import Subtabs from '../lib/Subtabs.svelte';
  import DataTable from '../lib/DataTable.svelte';

  const thingColumn = (label) => [{ key: 'thing', label, grow: 1, min: 80, text: (t) => t }];
  const encode = encodeURIComponent;

  let newUser = '';
  let strip;

  $: users = [...new Set([...$userInfos.keys(), ...$profileRequests.keys()])].sort(
    compareNames,
  );
  $: wanted = $route.items.profiles ?? null;
  $: selected = wanted ? (users.includes(wanted) ? wanted : null) : (users[0] ?? null);
  $: info = selected ? ($userInfos.get(selected) ?? null) : null;
  $: request = selected ? ($profileRequests.get(selected) ?? null) : null;
  $: items = users.map((user) => ({ id: user, label: user }));

  function openNew() {
    const username = newUser.trim();
    if (!username) return;
    openUserInfo(username);
    newUser = '';
  }

  function close(username) {
    strip.leave(username, selected);
    act(() => del(`/users/${encode(username)}/info`), {
      failed: `Profile of ${username} not closed`,
      then: () => dropProfileRequest(username),
      done: `Closed profile of ${username}`,
      action: { label: 'Undo', run: () => openUserInfo(username) },
    });
  }

  function closeAll() {
    const open = [...users];
    forget('profiles', selected);
    const closeOne = (user) =>
      del(`/users/${encode(user)}/info`).then(() => dropProfileRequest(user));
    act(() => Promise.all(open.map(closeOne)), {
      failed: 'Profiles not closed',
      done: `Closed ${plural(open.length, 'profile')}`,
      action: { label: 'Undo', run: () => open.forEach(requestProfile) },
    });
  }

  function tabMenu(event, username) {
    openMenu(event, [
      ...userMenu(username, { current: 'profile' }),
      { sep: true },
      { label: 'Close All Profiles', action: closeAll },
      { sep: true },
      { label: 'Close Profile', action: () => close(username) },
    ]);
  }

  function interestMenu(rows, point) {
    const thing = rows[0];
    const isLiked = $interests.liked.includes(thing);
    const isHated = $interests.hated.includes(thing);
    const toggle = (kind, on) =>
      act(() => post(`/interests/${on ? 'remove' : 'add'}`, { kind, thing }), {
        failed: `"${thing}" not changed`,
      });
    openMenuAt(point, [
      { label: 'Search for Item', primary: true, action: () => openSearch(thing) },
      {
        label: 'Recommendations for Item',
        action: () =>
          act(() => post('/interests/item', { thing }), {
            failed: `Recommendations for "${thing}" not requested`,
          }),
      },
      { sep: true },
      { label: 'I Like This', checked: isLiked, action: () => toggle('liked', isLiked) },
      { label: 'I Dislike This', checked: isHated, action: () => toggle('hated', isHated) },
    ]);
  }
</script>

<div class="toolbar">
  <input {...noAutofill}
    data-primary
    placeholder="Open profile of…"
    bind:value={newUser}
    on:keydown={onEnter(openNew)}
  />
  <button on:click={openNew}>Open Profile</button>
</div>

<Subtabs
  tab="profiles"
  {items}
  active={selected}
  bind:this={strip}
  onselect={(user) => go('profiles', user)}
  onclose={close}
  onmenu={tabMenu}
/>

{#if info}
  <div class="toolbar">
    <h3 class="fill">{info.username}</h3>
    <button on:click={() => requestProfile(info.username)}>Refresh</button>
    {#if info.received && request?.failed}
      <span class="notice">{request.failed}</span>
    {/if}
  </div>
  <div class="split scrolling">
    <div class="main">
      <h3>Description</h3>
      {#if info.received}
        <pre class="description">{#each segments(info.description) as part}{#if part.link && !part.text.startsWith('slsk:')}<a href={part.text} target="_blank" rel="noopener noreferrer">{part.text}</a>{:else}{part.text}{/if}{/each}</pre>
      {:else}
        <p class="hint">
          {#if request?.failed}
            {request.failed}
          {:else if request}
            Waiting for {info.username} to answer…
          {:else}
            No answer from {info.username} yet.
          {/if}
        </p>
      {/if}
      <div class="split short">
        <div class="main">
          <DataTable
            id="profile-likes"
            label="{info.username}'s likes"
            rows={info.interests_liked}
            key={(t) => t}
            columns={thingColumn('Likes')}
            viewKey={info.username}
            copyText={(t) => t}
            empty="None listed."
            onactivate={(rows) => openSearch(rows[0])}
            onmenu={interestMenu}
          />
        </div>
        <div class="main">
          <DataTable
            id="profile-dislikes"
            label="{info.username}'s dislikes"
            rows={info.interests_hated}
            key={(t) => t}
            columns={thingColumn('Dislikes')}
            viewKey={info.username}
            copyText={(t) => t}
            empty="None listed."
            onactivate={(rows) => openSearch(rows[0])}
            onmenu={interestMenu}
          />
        </div>
      </div>
    </div>
    <div class="side">
      {#if info.picture_base64}
        <img
          class="picture"
          src="data:image;base64,{info.picture_base64}"
          alt="{info.username}'s picture"
        />
      {/if}
      <dl class="facts">
        <dt>Shared files</dt>
        <dd>{info.stats ? formatCount(info.stats.files) : 'Unknown'}</dd>
        <dt>Shared folders</dt>
        <dd>{info.stats ? formatCount(info.stats.dirs) : 'Unknown'}</dd>
        <dt>Upload speed</dt>
        <dd>{info.stats ? formatSpeed(info.stats.avgspeed) : 'Unknown'}</dd>
        <dt>Free upload slot</dt>
        <dd>{info.received ? (info.slots_available ? 'Yes' : 'No') : 'Unknown'}</dd>
        <dt>Upload slots</dt>
        <dd>{info.received ? formatCount(info.upload_slots) : 'Unknown'}</dd>
        <dt>Queued uploads</dt>
        <dd>{info.received ? formatCount(info.queue_size) : 'Unknown'}</dd>
      </dl>
    </div>
  </div>
{:else if request}
  <p class={request.failed ? 'notice' : 'hint'}>
    {request.failed ?? `Waiting for ${selected} to answer…`}
  </p>
{:else if wanted}
  <p class="hint">
    The profile of {wanted} is not open.
    <button class="link" on:click={() => openUserInfo(wanted)}>Open Profile</button>
  </p>
{:else if !users.length}
  <p class="hint">No open profiles.</p>
{/if}

