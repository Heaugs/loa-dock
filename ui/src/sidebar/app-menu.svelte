<!--
  Right-click menu for one app. The rail is too narrow for it, so Rust widens this WebView while the
  menu is open and clips it to the rail plus the menu; the page around it stays visible and clickable.
-->
<script lang="ts">
  import { tick } from "svelte";
  import * as ContextMenu from "$lib/components/ui/context-menu/index.js";
  import { t } from "$lib/i18n/index.svelte";
  import { invoke } from "$lib/tauri";

  type Action =
    | "reload"
    | "reset-home"
    | "copy-url"
    | "open-browser"
    | "hibernate-now"
    | "toggle-keep-alive"
    | "move-up"
    | "move-down"
    | "edit-app"
    | "remove-app";

  interface AppMenu {
    canSleep: boolean;
    keepAlive: boolean;
    canMoveUp: boolean;
    canMoveDown: boolean;
    canRemove: boolean;
  }

  const RAIL_WIDTH = 56;
  const MENU_RADIUS = 8;

  let {
    onclose,
    onerror,
  }: { onclose: (id: string) => void; onerror: (error: unknown) => void } = $props();

  let appId = $state("");
  let menu = $state.raw<AppMenu | null>(null);
  let open = $state(false);
  /** True from `show` until the menu is placed, while `open` alone does not cover it. */
  let opening = false;
  let trigger = $state<HTMLElement | null>(null);
  let content = $state<HTMLElement | null>(null);
  /** Identifies the latest `show` or `hide`, so an older `show` stops at its next step. */
  let request = 0;

  const nextFrame = () => new Promise(requestAnimationFrame);

  export async function show(id: string, clientX: number, clientY: number) {
    const current = ++request;
    open = false;
    opening = true;
    const next = await invoke<AppMenu | null>("open_app_menu", { id }).catch(() => null);
    if (current !== request) return;
    if (!next) return hide();
    // The menu is positioned against the viewport, so wait until the wider one is in place.
    for (let frame = 0; window.innerWidth <= RAIL_WIDTH && frame < 60; frame++) await nextFrame();
    if (current !== request) return;
    if (window.innerWidth <= RAIL_WIDTH) return hide();
    appId = id;
    menu = next;
    await tick();
    // Svelte delegates `contextmenu`, so the event has to bubble.
    trigger?.dispatchEvent(
      new MouseEvent("contextmenu", { clientX, clientY, bubbles: true, cancelable: true }),
    );

    let last = "";
    for (let frame = 0; frame < 60; frame++) {
      await nextFrame();
      if (current !== request) return;
      // The wrapper carries the final position; it sits off-screen until that is known.
      const rect = content?.parentElement?.getBoundingClientRect();
      if (!rect?.width || rect.top < 0) continue;
      const { x, y, width, height } = rect;
      const area = { x, y, width, height, radius: MENU_RADIUS };
      if (JSON.stringify(area) === last) {
        opening = false;
        await invoke("reveal_app_menu", { area });
        return;
      }
      last = JSON.stringify(area);
    }
    hide();
  }

  function hide() {
    request++;
    opening = false;
    open = false;
    invoke("close_app_menu");
  }

  function run(action: Action) {
    invoke("run_app_menu_action", { id: appId, action }).catch(onerror);
  }
</script>

<!-- A window resize puts the sidebar back to the rail width. -->
<svelte:window
  onblur={() => (open || opening) && hide()}
  onresize={() => open && window.innerWidth <= RAIL_WIDTH && hide()}
/>

<ContextMenu.Root bind:open onOpenChange={(value) => !value && hide()}>
  <ContextMenu.Trigger bind:ref={trigger} class="hidden" />
  <ContextMenu.Content
    bind:ref={content}
    class="w-52"
    collisionPadding={4}
    preventScroll={false}
    aria-label={t("menu.label")}
    onCloseAutoFocus={(event) => {
      event.preventDefault();
      onclose(appId);
    }}
  >
    {#if menu}
      <ContextMenu.Group>
        <ContextMenu.GroupHeading>{t("menu.page")}</ContextMenu.GroupHeading>
        <ContextMenu.Item onSelect={() => run("reload")}>
          {t("menu.reload")}<ContextMenu.Shortcut>Ctrl+R</ContextMenu.Shortcut>
        </ContextMenu.Item>
        <ContextMenu.Item onSelect={() => run("reset-home")}>
          {t("menu.home")}<ContextMenu.Shortcut>Alt+Home</ContextMenu.Shortcut>
        </ContextMenu.Item>
        <ContextMenu.Item onSelect={() => run("copy-url")}>{t("menu.copyUrl")}</ContextMenu.Item>
        <ContextMenu.Item onSelect={() => run("open-browser")}>{t("menu.openBrowser")}</ContextMenu.Item>
      </ContextMenu.Group>
      <ContextMenu.Separator />
      <ContextMenu.Group>
        <ContextMenu.GroupHeading>{t("menu.sleep")}</ContextMenu.GroupHeading>
        <ContextMenu.Item disabled={!menu.canSleep} onSelect={() => run("hibernate-now")}>
          {t("menu.sleepNow")}
        </ContextMenu.Item>
        <ContextMenu.CheckboxItem
          checked={menu.keepAlive}
          closeOnSelect
          onSelect={() => run("toggle-keep-alive")}
        >
          {t("menu.keepAlive")}
        </ContextMenu.CheckboxItem>
      </ContextMenu.Group>
      <ContextMenu.Separator />
      <ContextMenu.Group>
        <ContextMenu.GroupHeading>{t("menu.website")}</ContextMenu.GroupHeading>
        <ContextMenu.Item disabled={!menu.canMoveUp} onSelect={() => run("move-up")}>
          {t("menu.moveUp")}<ContextMenu.Shortcut>Alt+↑</ContextMenu.Shortcut>
        </ContextMenu.Item>
        <ContextMenu.Item disabled={!menu.canMoveDown} onSelect={() => run("move-down")}>
          {t("menu.moveDown")}<ContextMenu.Shortcut>Alt+↓</ContextMenu.Shortcut>
        </ContextMenu.Item>
        <ContextMenu.Item onSelect={() => run("edit-app")}>{t("menu.edit")}</ContextMenu.Item>
      </ContextMenu.Group>
      <ContextMenu.Separator />
      <ContextMenu.Group aria-label={t("menu.removeGroup")}>
        <ContextMenu.Item
          variant="destructive"
          disabled={!menu.canRemove}
          onSelect={() => run("remove-app")}
        >
          {t("menu.remove")}
        </ContextMenu.Item>
      </ContextMenu.Group>
    {/if}
  </ContextMenu.Content>
</ContextMenu.Root>
