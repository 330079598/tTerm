import React, { useEffect, useRef, useState } from "react"
import { createPortal } from "react-dom"
import {
  LayoutTemplate,
  Plus,
  X,
  Copy,
  ClipboardPaste,
  Terminal,
  Server,
  FolderOpen,
  Zap,
  Edit,
  Palette,
  Type,
  Languages,
  Shield,
  Pin,
  PinOff,
  PanelLeft,
  PanelRight,
  PanelTop,
  PanelBottom,
  Search,
  Star,
  ArrowUpFromLine,
  ArrowDownToLine,
  RotateCcw,
  SendToBack,
  CircleDot,
  Square,
  FileDown,
  Highlighter,
  Bot,
  FolderDown,
  ScrollText,
  FileArchive,
  PackageOpen,
  Maximize2,
  Minimize2,
  SquareArrowOutUpRight,
  Columns2,
  ExternalLink,
  AppWindow,
  FilePen,
} from "lucide-react"
import { useShortcutLabel } from "@/contexts/KeymapContext"
import { TabContextMenuAction } from "@/types/tab"
import { restoreFocus } from "@/lib/terminalFocus"
import { cn } from "@/lib/utils"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"

interface ContextMenuProps {
  "data-parity"?: string
  x: number
  y: number
  actions: TabContextMenuAction[]
  onAction: (action: string) => void
  onClose: () => void
}

const getActionIcon = (icon?: string) => {
  switch (icon) {
    case "plus":
      return <Plus size={14} aria-hidden="true" />
    case "x":
      return <X size={14} aria-hidden="true" />
    case "copy":
      return <Copy size={14} aria-hidden="true" />
    case "paste":
      return <ClipboardPaste size={14} aria-hidden="true" />
    case "search":
      return <Search size={14} aria-hidden="true" />
    case "star":
      return <Star size={14} aria-hidden="true" />
    case "edit":
      return <Edit size={14} aria-hidden="true" />
    case "terminal":
      return <Terminal size={14} aria-hidden="true" />
    case "server":
      return <Server size={14} aria-hidden="true" />
    case "folder":
      return <FolderOpen size={14} aria-hidden="true" />
    case "zap":
      return <Zap size={14} aria-hidden="true" />
    case "palette":
      return <Palette size={14} aria-hidden="true" />
    case "type":
      return <Type size={14} aria-hidden="true" />
    case "languages":
      return <Languages size={14} aria-hidden="true" />
    case "shield":
      return <Shield size={14} aria-hidden="true" />
    case "pin":
      return <Pin size={14} aria-hidden="true" />
    case "pin-off":
      return <PinOff size={14} aria-hidden="true" />
    case "split-right":
      return <PanelRight size={14} aria-hidden="true" />
    case "split-left":
      return <PanelLeft size={14} aria-hidden="true" />
    case "split-down":
      return <PanelBottom size={14} aria-hidden="true" />
    case "split-above":
      return <PanelTop size={14} aria-hidden="true" />
    case "upload":
      return <ArrowUpFromLine size={14} aria-hidden="true" />
    case "rotate-ccw":
      return <RotateCcw size={14} aria-hidden="true" />
    case "collapse-tab":
      return <SendToBack size={14} aria-hidden="true" />
    case "download":
      return <ArrowDownToLine size={14} aria-hidden="true" />
    case "record":
      return <CircleDot size={14} aria-hidden="true" />
    case "record-stop":
      return <Square size={14} aria-hidden="true" />
    case "file-down":
      return <FileDown size={14} aria-hidden="true" />
    case "folder-down":
      return <FolderDown size={14} aria-hidden="true" />
    case "archive":
      return <FileArchive size={14} aria-hidden="true" />
    case "extract":
      return <PackageOpen size={14} aria-hidden="true" />
    case "highlighter":
      return <Highlighter size={14} aria-hidden="true" />
    case "bot":
      return <Bot size={14} aria-hidden="true" />
    case "scroll-text":
      return <ScrollText size={14} aria-hidden="true" />
    case "maximize":
      return <Maximize2 size={14} aria-hidden="true" />
    case "minimize":
      return <Minimize2 size={14} aria-hidden="true" />
    case "move-out":
      return <SquareArrowOutUpRight size={14} aria-hidden="true" />
    case "unsplit":
      return <Columns2 size={14} aria-hidden="true" />
    case "layout":
      return <LayoutTemplate size={14} aria-hidden="true" />
    case "external-link":
      return <ExternalLink size={14} aria-hidden="true" />
    case "app-window":
      return <AppWindow size={14} aria-hidden="true" />
    case "file-pen":
      return <FilePen size={14} aria-hidden="true" />
    default:
      return null
  }
}

/** Where a menu of `rect`'s size opened at `x`, `y` goes to stay 10px inside the window. */
function fitInViewport(x: number, y: number, rect: DOMRect) {
  const adjustedX = x + rect.width > window.innerWidth ? window.innerWidth - rect.width - 10 : x
  const adjustedY = y + rect.height > window.innerHeight ? window.innerHeight - rect.height - 10 : y
  return { left: Math.max(10, adjustedX), top: Math.max(10, adjustedY) }
}

function getMenuItemIndices(actions: TabContextMenuAction[]) {
  const indices: number[] = []
  for (let i = 0; i < actions.length; i++) {
    if (!actions[i].separator && !actions[i].disabled) {
      indices.push(i)
    }
  }
  return indices
}

export const ContextMenu: React.FC<ContextMenuProps> = ({
  x,
  y,
  actions,
  onAction,
  onClose,
  "data-parity": parityId,
}) => {
  const menuRef = useRef<HTMLDivElement>(null)
  const enabledIndices = getMenuItemIndices(actions)
  const shortcutLabel = useShortcutLabel()
  const [focusIndex, setFocusIndex] = useState(() => enabledIndices[0] ?? -1)
  // Read before the menu takes the focus.
  const [openedFrom] = useState(() => document.activeElement)

  // Closing removes the focused item. Unless the chosen action put the focus
  // somewhere, such as a dialog's input, it goes back where it was.
  useEffect(
    () => () => {
      const focused = document.activeElement
      if (!focused || focused === document.body) restoreFocus(openedFrom)
    },
    [openedFrom]
  )

  const [position, setPosition] = useState({ left: x, top: y })

  React.useLayoutEffect(() => {
    // Measure-then-reposition before paint; needs the rendered size.
    const rect = menuRef.current?.getBoundingClientRect()
    setPosition(rect ? fitInViewport(x, y, rect) : { left: x, top: y })
  }, [x, y])

  // Focus the menuitem element when focusIndex changes
  useEffect(() => {
    if (focusIndex >= 0 && menuRef.current) {
      const targetItem = menuRef.current.querySelector<HTMLElement>(
        `[role="menuitem"][data-action-index="${focusIndex}"]`
      )
      targetItem?.focus()
    }
  }, [focusIndex])

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault()
        onClose()
        return
      }

      if (enabledIndices.length === 0) return

      const currentPos = enabledIndices.indexOf(focusIndex)

      switch (e.key) {
        case "ArrowDown": {
          e.preventDefault()
          const nextPos = currentPos < enabledIndices.length - 1 ? currentPos + 1 : 0
          setFocusIndex(enabledIndices[nextPos])
          break
        }
        case "ArrowUp": {
          e.preventDefault()
          const prevPos = currentPos > 0 ? currentPos - 1 : enabledIndices.length - 1
          setFocusIndex(enabledIndices[prevPos])
          break
        }
        case "Home": {
          e.preventDefault()
          setFocusIndex(enabledIndices[0])
          break
        }
        case "End": {
          e.preventDefault()
          setFocusIndex(enabledIndices[enabledIndices.length - 1])
          break
        }
        case "Tab": {
          e.preventDefault()
          if (e.shiftKey) {
            const prevPos = currentPos > 0 ? currentPos - 1 : enabledIndices.length - 1
            setFocusIndex(enabledIndices[prevPos])
          } else {
            const nextPos = currentPos < enabledIndices.length - 1 ? currentPos + 1 : 0
            setFocusIndex(enabledIndices[nextPos])
          }
          break
        }
      }
    }

    document.addEventListener("keydown", handleKeyDown)
    return () => document.removeEventListener("keydown", handleKeyDown)
  }, [enabledIndices, focusIndex, onClose])

  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) onClose()
    }
    document.addEventListener("mousedown", handleClickOutside)
    return () => document.removeEventListener("mousedown", handleClickOutside)
  }, [onClose])

  const menu = (
    <div
      ref={menuRef}
      style={{ position: "fixed", left: position.left, top: position.top, zIndex: 9999 }}
    >
      <Card
        data-parity={parityId}
        data-slot="context-menu-content"
        data-state="open"
        role="menu"
        className="bg-popover w-[min(16rem,calc(100vw-20px))] min-w-52 rounded-md py-1 shadow-lg"
      >
        <CardContent data-slot="body" className="p-1">
          {actions.map((action, index) => {
            if (action.separator) {
              return (
                <div
                  key={index}
                  data-slot={`separator-${index}`}
                  role="separator"
                  className="bg-border my-1 h-px"
                />
              )
            }
            const isFocused = focusIndex === index
            const shortcut = shortcutLabel(action.shortcut)
            const icon = getActionIcon(action.icon)
            return (
              <Button
                key={index}
                type="button"
                variant="ghost"
                role="menuitem"
                data-slot={`item-${index}`}
                data-action-index={index}
                disabled={action.disabled}
                tabIndex={isFocused ? 0 : -1}
                onFocus={() => setFocusIndex(index)}
                onClick={() => {
                  if (!action.disabled) {
                    onAction(action.action)
                    onClose()
                  }
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault()
                    if (!action.disabled) {
                      onAction(action.action)
                      onClose()
                    }
                  }
                }}
                className={cn(
                  "h-auto w-full justify-start gap-1.5 px-2 py-1.5 text-left text-sm font-normal whitespace-normal",
                  action.disabled && "cursor-not-allowed opacity-40"
                )}
                aria-label={action.label}
              >
                {icon &&
                  React.cloneElement(icon, {
                    "data-slot": `icon-${index}`,
                  } as React.SVGProps<SVGSVGElement>)}
                <span data-slot={`label-${index}`}>{action.label}</span>
                {shortcut && (
                  <kbd
                    data-slot={`shortcut-${index}`}
                    className="text-muted-foreground ml-auto shrink-0 pl-3 font-sans text-xs"
                  >
                    {shortcut}
                  </kbd>
                )}
              </Button>
            )
          })}
        </CardContent>
      </Card>
    </div>
  )

  // Keep viewport coordinates independent from transformed ancestors such as the SFTP drawer.
  return typeof document === "undefined" ? menu : createPortal(menu, document.body)
}
