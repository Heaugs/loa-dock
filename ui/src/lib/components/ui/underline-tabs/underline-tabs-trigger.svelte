<!-- `action` renders beside the tab button, never inside it: buttons cannot be nested. -->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { prefersReducedMotion } from "svelte/motion";
	import { Tabs as TabsPrimitive } from "bits-ui";
	import { cn } from "$lib/utils.js";
	import { getUnderlineTabs, receive, send } from "./underline-tabs.svelte.js";

	let {
		ref = $bindable(null),
		value,
		class: className,
		onfocus,
		onblur,
		children,
		action,
		...restProps
	}: TabsPrimitive.TriggerProps & { action?: Snippet } = $props();

	const tabs = getUnderlineTabs();
	const motion = (name: string, duration: number) => ({
		key: `${tabs.id}-${name}`,
		duration: prefersReducedMotion.current ? 0 : duration,
	});
</script>

<div
	class="relative h-full shrink-0"
	role="presentation"
	onmouseenter={() => tabs.enter(value)}
	onmouseleave={() => tabs.leave(value)}
>
	<TabsPrimitive.Trigger
		bind:ref
		{value}
		data-slot="underline-tabs-trigger"
		class={cn(
			"peer data-active:text-foreground text-muted-foreground relative z-2 inline-flex h-[calc(100%-3px)] items-center justify-center gap-1.5 px-3 py-1 text-sm font-medium whitespace-nowrap transition-colors outline-none disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
			tabs.isHovered && tabs.hoveredTab === value && "text-foreground",
			className
		)}
		onfocus={(event) => {
			tabs.enter(value);
			onfocus?.(event);
		}}
		onblur={(event) => {
			tabs.leave(value);
			onblur?.(event);
		}}
		{...restProps}
	>
		{@render children?.()}
	</TabsPrimitive.Trigger>
	{@render action?.()}
	{#if tabs.hoveredTab === value}
		<div
			class={cn(
				"bg-accent peer-focus-visible:ring-ring absolute inset-y-0 z-1 my-auto h-7 w-full rounded-md opacity-0 transition-opacity duration-300 peer-focus-visible:opacity-100 peer-focus-visible:ring-2 peer-focus-visible:ring-inset",
				tabs.isHovered && "opacity-100"
			)}
			in:receive={motion("hover", 300)}
			out:send={motion("hover", 300)}
		></div>
	{/if}
	{#if tabs.value === value}
		<div
			class="bg-primary absolute bottom-0 z-1 h-0.5 w-full forced-colors:bg-[Highlight]"
			in:receive={motion("active", 200)}
			out:send={motion("active", 200)}
		></div>
	{/if}
</div>
