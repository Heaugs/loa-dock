// Adapted from shadcn-svelte-extras `underline-tabs` (MIT, Copyright (c) 2024 Aidan Bleser), with getters
// and Svelte's own context in place of `runed` and `svelte-toolbelt`.
import { getContext, setContext } from "svelte";
import { crossfade } from "svelte/transition";

export const [send, receive] = crossfade({ duration: (distance) => Math.sqrt(distance * 200) });

interface RootOptions {
	readonly id: string;
	readonly value: string;
}

class UnderlineTabsState {
	hoveredTab = $state<string | null>(null);
	isHovered = $state(false);
	#options: RootOptions;

	constructor(options: RootOptions) {
		this.#options = options;
		this.hoveredTab = options.value;
	}

	get id() {
		return this.#options.id;
	}

	get value() {
		return this.#options.value;
	}

	enter(tab: string) {
		this.isHovered = true;
		this.hoveredTab = tab;
	}

	leave(tab: string) {
		if (this.hoveredTab === tab) this.isHovered = false;
	}
}

const KEY = Symbol("underline-tabs");

/** `options` must use getters, so the state follows the component's props. */
export const setUnderlineTabs = (options: RootOptions) =>
	setContext(KEY, new UnderlineTabsState(options));

export const getUnderlineTabs = () => getContext<UnderlineTabsState>(KEY);
