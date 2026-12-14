import { defineConfig } from 'vitepress'

const base = process.env.DOCS_BASE ?? '/conveyor-belt-engine/docs/'
const viewerUrl = 'https://lightmain.github.io/conveyor-belt-engine/'
const repoUrl = 'https://github.com/lightmain/conveyor-belt-engine'

export default defineConfig({
  title: 'conveyor-belt-engine',
  base,
  appearance: 'dark',
  lastUpdated: false,

  head: [
    ['meta', { name: 'theme-color', content: '#11171d' }],
  ],

  locales: {
    root: {
      label: 'English',
      lang: 'en-US',
      description: 'Deterministic fixed-point conveyor belt simulation engine in Rust',
      themeConfig: {
        outline: {
          level: [2, 3],
          label: 'On this page',
        },
        nav: [
          { text: 'Live Demo', link: `${viewerUrl}?lang=en` },
        ],
        sidebar: [
          {
            text: 'Overview',
            items: [
              { text: 'Introduction', link: '/' },
            ],
          },
          {
            text: 'API Reference',
            items: [
              { text: 'Types, Config & Errors', link: '/api/types-and-config' },
              { text: 'Network & Segment Topology', link: '/api/network-topology' },
              { text: 'Weighted Paths', link: '/api/weighted-paths' },
              { text: 'Devices, Mid-Belt & Routing', link: '/api/exchange-and-routing' },
              { text: 'Stepping, Sampling & Snapshots', link: '/api/simulation-and-snapshot' },
              { text: '2D Grid Adapter (grid_adapter)', link: '/api/grid-adapter' },
            ],
          },
          {
            text: 'Architecture & Benchmarks',
            items: [
              { text: 'Technical Principles & Benchmarks', link: '/principles-and-benchmarks' },
            ],
          },
        ],
        docFooter: {
          prev: 'Previous',
          next: 'Next',
        },
        returnToTopLabel: 'Back to top',
        sidebarMenuLabel: 'Menu',
        darkModeSwitchLabel: 'Appearance',
        langMenuLabel: 'Change language',
      },
    },

    zh: {
      label: '简体中文',
      lang: 'zh-CN',
      link: '/zh/',
      description: '确定性定点传送带仿真引擎 API 参考与技术文档',
      themeConfig: {
        outline: {
          level: [2, 3],
          label: '本页目录',
        },
        nav: [
          { text: '演示器', link: `${viewerUrl}?lang=zh` },
        ],
        sidebar: [
          {
            text: '概览',
            items: [
              { text: '简介', link: '/zh/' },
            ],
          },
          {
            text: 'API 参考',
            items: [
              { text: '基础类型、配置与错误', link: '/zh/api/types-and-config' },
              { text: '网络与段拓扑管理', link: '/zh/api/network-topology' },
              { text: '加权路径操作', link: '/zh/api/weighted-paths' },
              { text: '设备、中段插拔与路由', link: '/zh/api/exchange-and-routing' },
              { text: '步进、采样与快照', link: '/zh/api/simulation-and-snapshot' },
              { text: '2D 网格适配层 (grid_adapter)', link: '/zh/api/grid-adapter' },
            ],
          },
          {
            text: '原理与基准',
            items: [
              { text: '技术原理与性能测试', link: '/zh/principles-and-benchmarks' },
            ],
          },
        ],
        docFooter: {
          prev: '上一节',
          next: '下一节',
        },
        returnToTopLabel: '回到顶部',
        sidebarMenuLabel: '目录',
        darkModeSwitchLabel: '主题',
        langMenuLabel: '切换语言',
      },
    },
  },

  themeConfig: {
    siteTitle: 'conveyor-belt-engine',

    socialLinks: [
      { icon: 'github', link: repoUrl },
    ],

    search: {
      provider: 'local',
      options: {
        locales: {
          zh: {
            translations: {
              button: {
                buttonText: '搜索 API 或主题',
                buttonAriaLabel: '搜索文档',
              },
              modal: {
                noResultsText: '未找到匹配内容',
                resetButtonTitle: '清除查询',
                footer: {
                  selectText: '跳转',
                  navigateText: '切换',
                  closeText: '关闭',
                },
              },
            },
          },
        },
      },
    },
  },
})
