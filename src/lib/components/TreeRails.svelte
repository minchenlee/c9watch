<script lang="ts">
	/**
	 * Continuous branch lines for a tree drawn as separate rows (History BY
	 * TREE, the REVIEW list and its tree card), like the Monitor's tree:
	 * each row draws the trunks of the levels that go on past it, its own
	 * trunk from the row above down to its middle (and on, unless it is the
	 * last child), and the branch into the row. The parent row must be
	 * `position: relative`; lines reach `gap` px past the row's top and
	 * bottom to join across the space between rows.
	 */
	let {
		depth,
		last,
		rails = [],
		base = 20,
		step = 18,
		mid = 18,
		gap = 0,
		reach = step - 6,
		opens = false,
		inferred = false
	}: {
		/** 1 for a child of the top row. */
		depth: number;
		/** The last child of its parent: its trunk stops at its middle. */
		last: boolean;
		/** Levels (1..depth-1) whose trunk passes this row. */
		rails?: number[];
		/** x of the level-1 trunk, in px from the row's left edge. */
		base?: number;
		/** px between levels. */
		step?: number;
		/** y of the branch, in px from the row's top. */
		mid?: number;
		gap?: number;
		/** Length of the branch into the row. */
		reach?: number;
		/** On a top row (depth 0): its children follow, so start the level-1 trunk at `opens` px. */
		opens?: number | false;
		inferred?: boolean;
	} = $props();

	const x = (level: number) => base + (level - 1) * step;
</script>

{#if depth === 0 && opens !== false}
	<span class="rails" aria-hidden="true" style:--gap="{gap}px">
		<span class="v rest" style:left="{x(1)}px" style:top="{opens}px"></span>
	</span>
{:else if depth > 0}
	<span class="rails" aria-hidden="true" style:--gap="{gap}px" style:--mid="{mid}px">
		{#each rails as level (level)}
			<span class="v full" style:left="{x(level)}px"></span>
		{/each}
		<span class="v top" class:dashed={inferred} style:left="{x(depth)}px"></span>
		{#if !last}<span class="v rest" style:left="{x(depth)}px"></span>{/if}
		<span class="h" class:dashed={inferred} style:left="{x(depth)}px" style:width="{reach}px"></span>
	</span>
{/if}

<style>
	.rails {
		position: absolute;
		inset: 0;
		pointer-events: none;
	}
	.v {
		position: absolute;
		border-left: 1px solid var(--text-muted);
	}
	.v.full {
		top: calc(-1 * var(--gap));
		bottom: calc(-1 * var(--gap));
	}
	.v.top {
		top: calc(-1 * var(--gap));
		height: calc(var(--mid) + var(--gap));
	}
	.v.rest {
		top: var(--mid);
		bottom: calc(-1 * var(--gap));
	}
	.h {
		position: absolute;
		top: var(--mid);
		border-top: 1px solid var(--text-muted);
	}
	.dashed {
		border-left-style: dashed;
		border-top-style: dashed;
	}
</style>
