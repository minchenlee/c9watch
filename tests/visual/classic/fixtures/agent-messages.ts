/**
 * A conversation whose input holds messages other agents sent (served
 * only with the `agentMessages` option): one through Herdr Core, two
 * pasted in one turn, a Claude Code teammate's, and a person's turn that
 * only quotes a block. Synthetic, like every fixture here.
 */
import type { Conversation } from '../../../../src/lib/types';
import { FIXED_NOW, sessions } from './index';

const MIN = 60_000;
const iso = (minutesAgo: number) => new Date(FIXED_NOW - minutesAgo * MIN).toISOString();

export const agentMessagesSessionId = sessions[0].id;

export const agentMessagesConversation: Conversation = {
	sessionId: agentMessagesSessionId,
	provider: 'claudeCode',
	messages: [
		{ timestamp: iso(48), messageType: 'User', content: 'Add OAuth2 login with Google and GitHub providers' },
		{ timestamp: iso(47), messageType: 'Assistant', content: 'I wire both providers, then ask a Codex reviewer to check the callback for token leaks.' },
		{
			timestamp: iso(12),
			messageType: 'User',
			content: '<hc from="t7 review">The access token is written to the debug log in `src/auth/callback.ts:88`. Everything else looks fine.</hc>',
			sentBy: [{ from: 'review', address: 't7', source: 'herdrCore', body: 'The access token is written to the debug log in `src/auth/callback.ts:88`. Everything else looks fine.' }]
		},
		{ timestamp: iso(11), messageType: 'Assistant', content: 'Removing the token from the debug log.' },
		{
			timestamp: iso(9),
			messageType: 'User',
			content:
				'\n\n<pasted_content id="1">\n<hc from="t8 tests">12 of 12 callback tests pass.</hc>\n</pasted_content id="1">\n\n\n' +
				'<pasted_content id="2">\n<hc from="box/t2 deploy">Staging deploy is frozen until 18:00.</hc>\n</pasted_content id="2">\n',
			sentBy: [
				{ from: 'tests', address: 't8', source: 'herdrCore', body: '12 of 12 callback tests pass.' },
				{ from: 'deploy', address: 'box/t2', source: 'herdrCore', body: 'Staging deploy is frozen until 18:00.' }
			]
		},
		{
			timestamp: iso(7),
			messageType: 'User',
			content: '<teammate-message teammate_id="docs-writer" color="blue" summary="README updated">The README has the new login steps.</teammate-message>',
			sentBy: [{ from: 'docs-writer', source: 'teammate', body: 'The README has the new login steps.' }]
		},
		{ timestamp: iso(4), messageType: 'User', content: 'Also add the GitHub provider to the settings page. The reviewer wrote `<hc from="t7 review">` messages above.' },
		{ timestamp: iso(2), messageType: 'Assistant', content: 'Google and GitHub providers are wired. Next I install the passport strategy.' }
	]
};
