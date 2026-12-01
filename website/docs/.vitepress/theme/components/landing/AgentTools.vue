<script setup lang="ts">
import type { LandingData } from './landing.data.mjs'
import CopyButton from '../CopyButton.vue'
import { vReveal } from '../../composables/motion'

defineProps<{ agents: LandingData['agents']; install: LandingData['install'] }>()
</script>

<template>
  <div class="agent-install">
    <h3>Install for agents and CI</h3>
    <p>No prompts or arrow keys. Both commands install Mesh with default options and plain text status.</p>
    <div v-for="platform in install" :key="platform.id" class="agent-install-option">
      <p>{{ platform.label }}</p>
      <div class="cmd">
        <code>{{ platform.commands.agent }}</code>
        <CopyButton :text="platform.commands.agent" label="Copy" :action="`Copy ${platform.label} unattended install command`" />
      </div>
    </div>
    <div class="agent-install-links">
      <a class="link-arrow" href="/docs/getting-started/#install-for-agents-and-ci">Agent installation guide</a>
      <a class="link-arrow" href="/llms.txt">Machine-readable guide (llms.txt)</a>
    </div>
  </div>
  <div class="agents">
    <div v-reveal class="codecard on-night agents-code">
      <p class="agents-cmd"><span aria-hidden="true">$ </span>{{ agents.command }}</p>
      <pre class="code"><code v-html="agents.diagnostic" /></pre>
    </div>
    <ul class="agents-list">
      <li v-for="item in agents.items" :key="item.command" v-reveal>
        <code class="agents-item-cmd">{{ item.command }}</code>
        <p>{{ item.line }}</p>
      </li>
    </ul>
  </div>
</template>
