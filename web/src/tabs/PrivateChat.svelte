<script>
  import {
    chatPartners, conversations, unread, chatKey, closeChat, openChat, status,
  } from '../lib/stores.js';
  import { route, go, openPrivateChat, noAutofill } from '../lib/ui.js';
  import { del } from '../lib/api.js';
  import { act } from '../lib/act.js';
  import { plural } from '../lib/format.js';
  import { onEnter } from '../lib/keys.js';
  import { openMenu } from '../lib/menu.js';
  import { userMenu } from '../lib/usermenu.js';
  import { compareNames } from '../lib/sort.js';
  import Subtabs from '../lib/Subtabs.svelte';
  import MessageLog from '../lib/MessageLog.svelte';
  import Composer from '../lib/Composer.svelte';

  let newUser = '';
  let strip;
  let log;

  $: partners = [...$chatPartners].sort(compareNames);
  $: wanted = $route.items.chat;
  $: selected = wanted ? (partners.includes(wanted) ? wanted : null) : (partners[0] ?? null);
  $: items = partners.map((partner) => ({
    id: partner,
    label: partner,
    unread: $unread.has(chatKey(partner)),
  }));

  function openNew() {
    const username = newUser.trim();
    if (!username) return;
    openPrivateChat(username);
    newUser = '';
  }

  function close(username) {
    strip.leave(username, selected);
    closeChat(username);
  }

  function closeAll() {
    const open = [...partners];
    act(() => Promise.all(open.map((user) => del(`/chats/${encodeURIComponent(user)}`))), {
      failed: 'Chats not closed',
      done: `Closed ${plural(open.length, 'chat')}`,
      action: { label: 'Undo', run: () => open.forEach(openChat) },
    });
  }

  function tabMenu(event, partner) {
    openMenu(event, [
      ...userMenu(partner, { current: 'chat' }),
      { sep: true },
      { label: 'Close All Chats', action: closeAll },
      { sep: true },
      { label: 'Close Chat', action: () => close(partner) },
    ]);
  }
</script>

<div class="toolbar">
  <input {...noAutofill}
    placeholder="Open chat with…"
    bind:value={newUser}
    on:keydown={onEnter(openNew)}
  />
  <button on:click={openNew}>Open Chat</button>
</div>

<Subtabs
  tab="chat"
  {items}
  active={selected}
  bind:this={strip}
  onselect={(user) => go('chat', user)}
  onclose={close}
  onmenu={tabMenu}
/>

{#if selected}
  <MessageLog
    key={chatKey(selected)}
    messages={$conversations.get(chatKey(selected)) ?? []}
    self={$status.username}
    active={$route.tab === 'chat'}
    senderMenu={(e, sender) => openMenu(e, userMenu(sender, { current: 'chat' }))}
    bind:this={log}
  />
  <Composer key={chatKey(selected)} placeholder="Message {selected}…" onsent={() => log.toBottom()} />
{:else if !partners.length}
  <p class="hint">No open chats.</p>
{/if}
