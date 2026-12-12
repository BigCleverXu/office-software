import type { VariantProps } from 'class-variance-authority'
import { cva } from 'class-variance-authority'

export { default as Badge } from './Badge.vue'

export const badgeVariants = cva(
  'h-5 gap-1 rounded-full border border-transparent px-2 py-0.5 text-[11px] font-medium transition-all focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background aria-invalid:border-destructive aria-invalid:ring-2 aria-invalid:ring-destructive/30 has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 [&>svg]:size-3! group/badge inline-flex w-fit shrink-0 items-center justify-center overflow-hidden whitespace-nowrap [&>svg]:pointer-events-none',
  {
    variants: {
      variant: {
        default: 'bg-primary/10 text-primary [a]:hover:bg-primary/15',
        secondary: 'bg-muted text-muted-foreground [a]:hover:bg-muted/80',
        destructive:
          'bg-destructive/10 text-destructive [a]:hover:bg-destructive/15',
        outline:
          'border-border text-foreground [a]:hover:bg-muted [a]:hover:text-foreground',
        success: 'bg-success/12 text-success [a]:hover:bg-success/20',
        warning: 'bg-warning/12 text-warning [a]:hover:bg-warning/20',
        info: 'bg-info/12 text-info [a]:hover:bg-info/20',
        up: 'bg-up/12 text-up [a]:hover:bg-up/20',
        down: 'bg-down/12 text-down [a]:hover:bg-down/20',
        ghost: 'hover:bg-muted hover:text-muted-foreground',
        link: 'text-primary underline-offset-4 hover:underline'
      }
    },
    defaultVariants: {
      variant: 'default'
    }
  }
)
export type BadgeVariants = VariantProps<typeof badgeVariants>
