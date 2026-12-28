<script lang="ts">
	import { Tabs as TabsPrimitive } from "bits-ui";
	import { cn } from "$lib/utils.js";
	import { setUnderlineTabs } from "./underline-tabs.svelte.js";

	const uid = $props.id();

	let {
		ref = $bindable(null),
		value = $bindable(""),
		id = uid,
		class: className,
		...restProps
	}: Omit<TabsPrimitive.RootProps, "orientation" | "id"> & { id?: string } = $props();

	setUnderlineTabs({
		get id() {
			return id;
		},
		get value() {
			return value;
		},
	});
</script>

<TabsPrimitive.Root
	bind:ref
	bind:value
	{id}
	orientation="horizontal"
	data-slot="underline-tabs"
	class={cn("flex flex-col gap-2", className)}
	{...restProps}
/>
