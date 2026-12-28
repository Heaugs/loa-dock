<script lang="ts">
	import { Tabs as TabsPrimitive } from "bits-ui";
	import { cn } from "$lib/utils.js";

	let { ref = $bindable(null), class: className, ...restProps }: TabsPrimitive.ListProps = $props();
</script>

<TabsPrimitive.List
	bind:ref
	data-slot="underline-tabs-list"
	class={cn(
		"text-muted-foreground relative inline-flex h-9 max-w-full items-center justify-start overflow-x-auto overflow-y-hidden [scrollbar-width:none]",
		className
	)}
	{...restProps}
/>
