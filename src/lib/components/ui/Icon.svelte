<script module lang="ts">
	/**
	 * The app's line icons: one 24-unit grid, one stroke, square caps and
	 * mitred corners. Paths only, so a name can never carry markup.
	 */
	const PATHS = {
		monitor: 'M2 12h5l3-8 4 16 3-8h5',
		review: 'M3 3h18v18H3zM8 12l3 3 5-6',
		history: 'M3 3h18v18H3zM12 7v5l3 3',
		cost: 'M5 21v-9M12 21V3M19 21v-6',
		memory: 'M5 3h10l4 4v14H5zM9 12h6M9 16h6',
		settings: 'M3 7h9M18 7h3M12 4h6v6h-6zM3 17h3M12 17h9M6 14h6v6H6z',
		chevron: 'M6 9l6 6 6-6',
		refresh: 'M20 12a8 8 0 1 1-2.3-5.7L20 8.5M20 3v5.5h-5.5',
		thinking: 'M12 3l9 9-9 9-9-9z',
		tools: 'M4 6l6 6-6 6M13 18h7'
	} as const;

	export type IconName = keyof typeof PATHS;
</script>

<script lang="ts">
	interface Props {
		name: IconName;
		size?: number;
		strokeWidth?: number;
	}

	let { name, size = 12, strokeWidth = 2 }: Props = $props();
</script>

<svg
	class="c9-icon"
	aria-hidden="true"
	width={size}
	height={size}
	viewBox="0 0 24 24"
	fill="none"
	stroke="currentColor"
	stroke-width={strokeWidth}
	stroke-linecap="square"
	stroke-linejoin="miter"
>
	<path d={PATHS[name]} />
</svg>

<style>
	.c9-icon {
		display: block;
		flex-shrink: 0;
	}
</style>
