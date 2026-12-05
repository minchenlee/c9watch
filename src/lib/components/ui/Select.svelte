<script module lang="ts">
	let nextId = 0;

	export interface SelectOption<T extends string = string> {
		value: T;
		label: string;
		/** Small colour square before the label in the menu. null: an empty outline. */
		marker?: string | null;
	}
</script>

<script lang="ts" generics="T extends string">
	/**
	 * The app's dropdown. Replaces the native <select>, whose menu is drawn by
	 * the OS (rounded, translucent, system font) and cannot be styled.
	 *
	 * ARIA "select-only combobox": the trigger keeps focus and points at the
	 * highlighted option with aria-activedescendant. Keys: ArrowUp/ArrowDown
	 * (open or move), Home/End, Enter/Space (choose), Escape (close),
	 * Tab (close), and typing a letter jumps to the next matching option.
	 *
	 * Size: set --select-height and --select-font-size on the component, e.g.
	 * <Select --select-height="28px" ... />.
	 */
	import { onMount, tick } from 'svelte';

	interface Props {
		options: ReadonlyArray<SelectOption<T>>;
		value: T;
		onchange: (value: T) => void;
		ariaLabel: string;
		/** Trigger stretches to the height of its container. */
		fill?: boolean;
		/** Longest trigger width before the label is cut with an ellipsis. */
		maxWidth?: string;
		title?: string;
		/** Extra class on the root, for a parent's :global() layout rules. */
		class?: string;
	}

	let {
		options,
		value,
		onchange,
		ariaLabel,
		fill = false,
		maxWidth,
		title,
		class: className = ''
	}: Props = $props();

	const uid = `c9-select-${++nextId}`;
	let open = $state(false);
	let activeIndex = $state(0);
	let root = $state<HTMLDivElement>();
	let trigger = $state<HTMLButtonElement>();
	let menu = $state<HTMLDivElement>();
	let sizer = $state<HTMLDivElement>();
	let typed = '';
	let typedTimer: ReturnType<typeof setTimeout> | undefined;

	const selectedIndex = $derived(Math.max(0, options.findIndex((o) => o.value === value)));
	const selected = $derived(options[selectedIndex]);
	const hasMarkers = $derived(options.some((o) => o.marker !== undefined));
	const optionId = (index: number) => `${uid}-option-${index}`;

	/** Menu placement in viewport pixels; the menu lives on <body>. */
	let place = $state({ top: 0, left: 0, width: 0, maxHeight: 320, up: false });
	const GAP = 4;
	const EDGE = 8;

	/**
	 * Place the menu under the trigger (or above it when there is more room
	 * there), limited to the space actually left on screen. The menu is moved
	 * to <body>, so an ancestor with overflow: hidden (the Timeline pane)
	 * cannot clip it.
	 */
	function position() {
		if (!trigger) return;
		const r = trigger.getBoundingClientRect();
		const below = window.innerHeight - r.bottom - GAP - EDGE;
		const above = r.top - GAP - EDGE;
		const wanted = Math.min(320, menu?.scrollHeight ?? 320);
		const up = below < wanted && above > below;
		const maxHeight = Math.max(80, Math.min(320, up ? above : below));
		// Same width as the trigger, so both edges line up: the trigger is
		// already as wide as the widest option (see .sizer). A trigger made
		// narrower by its parent (icon only) gets a wider menu, right edges
		// aligned.
		let natural = 0;
		for (const row of sizer?.children ?? []) natural = Math.max(natural, (row as HTMLElement).scrollWidth + 2);
		// Rounding in scrollWidth: within 2px counts as fitting.
		const width = natural > r.width + 2 ? natural : r.width;
		let left = width > r.width ? r.right - width : r.left;
		left = Math.min(Math.max(EDGE, left), window.innerWidth - width - EDGE);
		place = { top: up ? r.top - GAP : r.bottom + GAP, left, width, maxHeight, up };
	}

	/** Svelte action: move the node to <body> while it exists. */
	function portal(node: HTMLElement) {
		document.body.appendChild(node);
		return { destroy: () => node.remove() };
	}

	async function show(index = selectedIndex) {
		activeIndex = index;
		open = true;
		position();
		await tick();
		position();
		scrollActiveIntoView();
	}

	function close(refocus = false) {
		open = false;
		if (refocus) trigger?.focus();
	}

	function choose(index: number) {
		const option = options[index];
		close(true);
		if (option && option.value !== value) onchange(option.value);
	}

	function move(index: number) {
		activeIndex = Math.min(options.length - 1, Math.max(0, index));
		scrollActiveIntoView();
	}

	function scrollActiveIntoView() {
		menu?.querySelector<HTMLElement>(`#${CSS.escape(optionId(activeIndex))}`)?.scrollIntoView({ block: 'nearest' });
	}

	function typeAhead(key: string) {
		clearTimeout(typedTimer);
		typed += key.toLowerCase();
		typedTimer = setTimeout(() => (typed = ''), 500);
		const start = open ? activeIndex : selectedIndex;
		// A repeated single letter cycles; a longer prefix stays on a match.
		const from = typed.length === 1 ? start + 1 : start;
		for (let i = 0; i < options.length; i += 1) {
			const index = (from + i) % options.length;
			if (options[index].label.toLowerCase().startsWith(typed)) {
				if (open) move(index);
				else void show(index);
				return;
			}
		}
	}

	function onkeydown(event: KeyboardEvent) {
		const { key } = event;
		if (!open) {
			if (key === 'ArrowDown' || key === 'ArrowUp' || key === 'Enter' || key === ' ') {
				event.preventDefault();
				void show();
			} else if (key === 'Home' || key === 'End') {
				event.preventDefault();
				void show(key === 'Home' ? 0 : options.length - 1);
			} else if (key.length === 1 && !event.metaKey && !event.ctrlKey && !event.altKey) {
				typeAhead(key);
			}
			return;
		}
		switch (key) {
			case 'ArrowDown':
				event.preventDefault();
				move(event.altKey ? options.length - 1 : activeIndex + 1);
				break;
			case 'ArrowUp':
				event.preventDefault();
				if (event.altKey) choose(activeIndex);
				else move(activeIndex - 1);
				break;
			case 'Home':
				event.preventDefault();
				move(0);
				break;
			case 'End':
				event.preventDefault();
				move(options.length - 1);
				break;
			case 'Enter':
			case ' ':
				event.preventDefault();
				choose(activeIndex);
				break;
			case 'Escape':
				event.preventDefault();
				event.stopPropagation();
				close();
				break;
			case 'Tab':
				close();
				break;
			default:
				if (key.length === 1 && !event.metaKey && !event.ctrlKey && !event.altKey) {
					event.preventDefault();
					typeAhead(key);
				}
		}
		// Keep these keys from reaching app-wide shortcuts while the menu is open.
		if (key !== 'Tab') event.stopPropagation();
	}

	function onfocusout(event: FocusEvent) {
		const next = event.relatedTarget as Node | null;
		if (!next || !root?.contains(next)) close();
	}

	onMount(() => {
		const onPointerDown = (event: PointerEvent) => {
			const target = event.target as Node;
			if (open && !root?.contains(target) && !menu?.contains(target)) close();
		};
		// Follow the trigger while the page scrolls or the window resizes.
		const onMove = (event: Event) => {
			if (!open) return;
			if (event.type === 'scroll' && menu?.contains(event.target as Node)) return;
			position();
		};
		window.addEventListener('scroll', onMove, true);
		window.addEventListener('resize', onMove);
		const onBlur = () => close();
		document.addEventListener('pointerdown', onPointerDown, true);
		window.addEventListener('blur', onBlur);
		return () => {
			document.removeEventListener('pointerdown', onPointerDown, true);
			window.removeEventListener('blur', onBlur);
			window.removeEventListener('scroll', onMove, true);
			window.removeEventListener('resize', onMove);
			clearTimeout(typedTimer);
		};
	});
</script>

<div class="c9-select {className}" class:fill style:max-width={maxWidth} bind:this={root} {onfocusout}>
	<button
		type="button"
		class="trigger"
		class:open
		role="combobox"
		aria-label={ariaLabel}
		aria-haspopup="listbox"
		aria-expanded={open}
		aria-controls={`${uid}-listbox`}
		aria-activedescendant={open ? optionId(activeIndex) : undefined}
		data-value={value}
		{title}
		bind:this={trigger}
		onclick={() => (open ? close() : void show())}
		{onkeydown}
	>
		<span class="label">{selected?.label ?? ''}</span>
		<svg class="chevron" aria-hidden="true" viewBox="0 0 10 6" width="9" height="6">
			<path d="M1 1l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" />
		</svg>
	</button>
	<div class="sizer" aria-hidden="true" bind:this={sizer}>
		{#each options as option (option.value)}
			<div class="option">
				{#if hasMarkers}<span class="marker"></span>{/if}
				<span class="option-label">{option.label}</span>
				<svg class="check" viewBox="0 0 10 8" width="10" height="8"></svg>
			</div>
		{/each}
	</div>
	{#if open}
		<div
			id={`${uid}-listbox`}
			class="menu"
			class:up={place.up}
			style:top="{place.top}px"
			style:left="{place.left}px"
			style:width="{place.width}px"
			style:max-height="{place.maxHeight}px"
			use:portal
			role="listbox"
			aria-label={ariaLabel}
			tabindex="-1"
			bind:this={menu}
		>
			{#each options as option, index (option.value)}
				<div
					id={optionId(index)}
					class="option"
					class:active={index === activeIndex}
					class:selected={option.value === value}
					role="option"
					aria-selected={option.value === value}
					tabindex="-1"
					onpointermove={() => (activeIndex = index)}
					onpointerdown={(event) => event.preventDefault()}
					onclick={() => choose(index)}
					onkeydown={onkeydown}
				>
					{#if hasMarkers}
						<span
							class="marker"
							class:filled={!!option.marker}
							style:--marker={option.marker ?? undefined}
							aria-hidden="true"
						></span>
					{/if}
					<span class="option-label">{option.label}</span>
					<svg class="check" aria-hidden="true" viewBox="0 0 10 8" width="10" height="8">
						<path d="M1 4l3 3 5-6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" />
					</svg>
				</div>
			{/each}
		</div>
	{/if}
</div>

<style>
	.c9-select {
		position: relative;
		display: inline-grid;
		grid-template-columns: minmax(0, auto);
		/* Row 1 trigger takes all the height; row 2 is the 0px sizer. */
		grid-template-rows: minmax(0, 1fr) 0;
		align-items: stretch;
		min-width: 0;
	}

	/* Invisible copy of the options: it sets the column width, so the
	   trigger and the open menu are the same width and both edges align. */
	.sizer {
		grid-row: 2;
		height: 0;
		overflow: hidden;
		visibility: hidden;
		border-inline: 1px solid transparent;
	}

	.c9-select.fill {
		align-self: stretch;
	}

	.trigger {
		grid-row: 1;
		width: 100%;
		display: inline-flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-sm);
		height: var(--select-height, 34px);
		min-width: 0;
		margin: 0;
		padding: 0 var(--space-sm);
		border: 1px solid var(--border-default);
		border-radius: 0;
		background: rgba(255, 255, 255, 0.03);
		color: var(--text-muted);
		font-family: var(--font-mono);
		font-size: var(--select-font-size, 11px);
		line-height: 1;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		white-space: nowrap;
		cursor: pointer;
		transition: color var(--transition-fast), border-color var(--transition-fast);
	}

	.fill .trigger {
		height: auto;
	}

	.trigger:hover,
	.trigger.open {
		color: var(--text-primary);
		border-color: var(--text-muted);
	}

	.trigger:focus-visible {
		color: var(--text-primary);
		border-color: var(--border-focus);
		outline: none;
	}

	.label {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.chevron {
		flex-shrink: 0;
		color: var(--text-muted);
		transition: transform var(--transition-fast);
	}

	.open .chevron {
		transform: rotate(180deg);
		color: var(--text-primary);
	}

	.menu {
		position: fixed;
		/* Above the expanded-card overlay (9999, earlier in <body>), under toasts. */
		z-index: 9999;
		overflow-y: auto;
		padding: 2px 0;
		border: 1px solid var(--border-default);
		border-radius: 0;
		background: var(--bg-elevated);
		box-shadow: 0 0 0 1px #000;
		outline: none;
	}

	.menu.up {
		transform: translateY(-100%);
	}

	.option {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-md);
		min-height: var(--select-option-height, 28px);
		padding: 0 var(--space-sm) 0 var(--space-md);
		color: var(--text-secondary);
		font-family: var(--font-mono);
		font-size: var(--select-font-size, 11px);
		text-transform: uppercase;
		letter-spacing: 0.05em;
		white-space: nowrap;
		cursor: pointer;
		user-select: none;
	}

	.option.active {
		color: var(--text-primary);
		background: var(--bg-card-hover);
		box-shadow: inset 2px 0 0 var(--text-primary);
	}

	.option.selected {
		color: var(--text-primary);
	}

	.option-label {
		flex: 1;
	}

	.marker {
		flex-shrink: 0;
		width: 6px;
		height: 6px;
		margin-right: calc(var(--space-sm) - var(--space-md));
		border: 1px solid var(--border-default);
	}

	.marker.filled {
		border-color: var(--marker);
		background: var(--marker);
	}

	.check {
		flex-shrink: 0;
		visibility: hidden;
	}

	.option.selected .check {
		visibility: visible;
	}

	@media (prefers-reduced-motion: reduce) {
		.trigger,
		.chevron {
			transition: none;
		}
	}
</style>
