<script lang="ts">
	// ▲ on a Monitor card or History row whose session has review flags:
	// one click opens its card in the REVIEW tab.
	import { reviewMarks, requestReview } from '$lib/stores/review';

	interface Props {
		sessionKey: string;
		/** `span` inside an element that is already a button (History rows). */
		as?: 'button' | 'span';
	}
	let { sessionKey, as = 'button' }: Props = $props();

	let mark = $derived($reviewMarks.get(sessionKey));
	let label = $derived(mark ? `${mark.flags} review flag${mark.flags === 1 ? '' : 's'}: ${mark.title.split('\n').join('; ')}. Open the review card.` : '');

	function open(event: Event) {
		event.stopPropagation();
		event.preventDefault();
		requestReview(sessionKey);
	}
</script>

{#if mark}
	{#if as === 'button'}
		<button type="button" class="review-mark" class:high={mark.level === 'check'} title={label} aria-label={label} onclick={open}>▲ {mark.flags} review</button>
	{:else}
		<span
			class="review-mark"
			class:high={mark.level === 'check'}
			role="link"
			tabindex="0"
			title={label}
			aria-label={label}
			onclick={open}
			onkeydown={(event) => { if (event.key === 'Enter' || event.key === ' ') open(event); }}
		>▲ {mark.flags} review</span>
	{/if}
{/if}

<style>
	.review-mark {
		display: inline-flex;
		align-items: center;
		gap: 2px;
		font-family: var(--font-mono);
		font-size: 10px;
		line-height: 1;
		letter-spacing: 0.04em;
		padding: 3px 5px;
		border: 1px solid rgba(var(--accent-amber-rgb), 0.55);
		color: var(--accent-amber);
		background: rgba(var(--accent-amber-rgb), 0.08);
		cursor: pointer;
		white-space: nowrap;
		flex-shrink: 0;
	}
	.review-mark.high {
		border-color: rgba(255, 60, 60, 0.6);
		color: var(--accent-red);
		background: rgba(255, 60, 60, 0.08);
	}
	.review-mark:hover { border-color: currentColor; }
</style>
