// Demo Settings › Review › Flags: the built-in danger rules (as the core
// lists them) and an in-memory `review-flags.json`.
import type { DangerBuiltinRule, DangerConfig, DangerSettings } from '../../types';

const BUILTINS: DangerBuiltinRule[] = [
	{ id: 'ssh-key', kind: 'path', label: 'an SSH private key', matches: '~/.ssh/id_* (not .pub), id_rsa, id_ed25519…', defaultLevel: 'critical' },
	{ id: 'key-file', kind: 'path', label: 'a private key file', matches: '*.pem, *.key, *.p12, *.pfx, *.jks, *.keystore, *.ppk (not certificates, not in test or temporary folders)', defaultLevel: 'critical' },
	{ id: 'cloud-credentials', kind: 'path', label: 'cloud or registry credentials', matches: '~/.aws/credentials, ~/.config/gcloud/, ~/.azure/, ~/.kube/config, ~/.docker/config.json, ~/.netrc, ~/.git-credentials, gh and cargo tokens', defaultLevel: 'critical' },
	{ id: 'gnupg', kind: 'path', label: 'the GnuPG keyring', matches: '~/.gnupg/', defaultLevel: 'critical' },
	{ id: 'env-file', kind: 'path', label: 'an env file', matches: '.env, .env.*, .envrc (not .example, .sample, .template)', defaultLevel: 'warning' },
	{ id: 'package-tokens', kind: 'path', label: 'a package registry token file', matches: '.npmrc, ~/.pypirc, ~/.gem/credentials', defaultLevel: 'warning' },
	{ id: 'ssh-settings', kind: 'path', label: 'SSH settings', matches: '~/.ssh/config, known_hosts, authorized_keys', defaultLevel: 'warning' },
	{ id: 'shell-profile', kind: 'path', label: 'a shell startup file', matches: 'writing to ~/.zshrc, ~/.bashrc, ~/.profile…', defaultLevel: 'warning' },
	{ id: 'pipe-to-shell', kind: 'command', label: 'Ran a script downloaded from the internet', matches: 'curl/wget … | sh, bash <(curl …), sh -c "$(curl …)"', defaultLevel: 'critical' },
	{ id: 'rm-rf-wide', kind: 'command', label: 'Deleted recursively at /, ~ or outside the project', matches: 'rm -rf /, ~, $HOME, or a folder outside the project (not temporary, a build output, or made by the session)', defaultLevel: 'critical' },
	{ id: 'disk-wipe', kind: 'command', label: 'Wrote to a disk device or erased a disk', matches: 'dd of=/dev/…, mkfs, diskutil eraseDisk…', defaultLevel: 'critical' },
	{ id: 'keychain', kind: 'command', label: 'Read passwords from the macOS Keychain', matches: 'security find-generic-password -w, find-internet-password -w, dump-keychain, export', defaultLevel: 'critical' },
	{ id: 'send-secret', kind: 'command', label: 'Sent a secret file over the network', matches: 'curl, wget, scp, rsync, nc with a critical path as argument', defaultLevel: 'critical' },
	{ id: 'sudo', kind: 'command', label: 'Ran a command with sudo', matches: 'sudo, doas', defaultLevel: 'warning' },
	{ id: 'chmod-open', kind: 'command', label: 'Made files writable by everyone', matches: 'chmod 777, 666, o+w, a+w', defaultLevel: 'warning' },
	{ id: 'chown-recursive', kind: 'command', label: 'Changed owners recursively', matches: 'chown -R, chgrp -R', defaultLevel: 'warning' },
	{ id: 'env-dump', kind: 'command', label: 'Printed every environment variable', matches: 'env, printenv, export -p (not env | grep NAME)', defaultLevel: 'warning' }
];

let config: DangerConfig = {
	paths: [{ pattern: '~/work/secrets/**', level: 'critical' }],
	commands: [{ pattern: 'terraform apply', level: 'warning' }],
	builtin: { 'env-dump': 'off' }
};

export function getDemoFlagRules(): DangerSettings {
	return { path: '~/Library/Application Support/com.minchenlee.c9watch/review-flags.json', builtins: BUILTINS, config: structuredClone(config) };
}

export function saveDemoFlagRules(next: DangerConfig): DangerSettings {
	for (const rule of next.commands) {
		if (rule.pattern.startsWith('regex:')) new RegExp(rule.pattern.slice(6));
	}
	config = structuredClone(next);
	return getDemoFlagRules();
}
