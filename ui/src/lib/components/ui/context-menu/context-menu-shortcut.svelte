<script lang="ts">
	import type { HTMLAttributes } from "svelte/elements";
	import { cn, type WithElementRef } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLSpanElement>> = $props();
</script>

<span
	bind:this={ref}
	data-slot="context-menu-shortcut"
	class={cn(
		"text-muted-foreground group-focus/context-menu-item:text-foreground ml-auto pl-2 text-[10px] whitespace-nowrap",
		className
	)}
	{...restProps}
>
	{@render children?.()}
</span>
