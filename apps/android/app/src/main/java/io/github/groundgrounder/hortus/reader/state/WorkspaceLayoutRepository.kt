// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.state

import io.github.groundgrounder.hortus.core.settings.ConfigJson
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption

internal class WorkspaceLayoutRepository(directory: File) {
    private val file = File(directory, "android-layout.json")

    fun read(): WorkspaceLayout = runCatching { decode(file.readText()) }.getOrDefault(WorkspaceLayout())

    fun write(layout: WorkspaceLayout) {
        file.parentFile?.mkdirs()
        val temporary = File.createTempFile(".android-layout-", ".tmp", file.parentFile)
        try {
            temporary.writeText(encode(layout))
            Files.move(
                temporary.toPath(), file.toPath(),
                StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE,
            )
        } finally {
            temporary.delete()
        }
    }

    companion object {
        fun encode(layout: WorkspaceLayout): String = """
            {
              "left": ${encodeSide(layout.left)},
              "right": ${encodeSide(layout.right)}
            }
        """.trimIndent() + "\n"

        fun decode(source: String): WorkspaceLayout = runCatching {
            val json = ConfigJson.read(source)
            val left = decodeSide(json["left"] as Map<*, *>)
            val right = decodeSide(json["right"] as Map<*, *>)
            val tools = (left.groups + right.groups).flatMap { it.tools }
            require(tools.size == WorkspaceTool.entries.size && tools.toSet().size == tools.size)
            WorkspaceLayout(left, right)
        }.getOrDefault(WorkspaceLayout())

        private fun encodeSide(side: SidebarLayout): String {
            val groups = side.groups.joinToString { group ->
                val members = group.tools.joinToString { "\"${it.name}\"" }
                """{"active": "${group.active.name}", "tools": [$members]}"""
            }
            return """{"visible": ${side.visible}, "upperFraction": ${side.upperFraction}, "groups": [$groups]}"""
        }

        private fun decodeSide(json: Map<*, *>): SidebarLayout {
            val groups = json["groups"] as List<*>
            require(groups.size in 1..2)
            val fraction = (json["upperFraction"] as Double).toFloat()
            require(fraction in 0f..1f)
            return SidebarLayout(
                groups = groups.map { value ->
                    val group = value as Map<*, *>
                    val active = WorkspaceTool.valueOf(group["active"] as String)
                    val members = (group["tools"] as List<*>).map { WorkspaceTool.valueOf(it as String) }
                    require(active in members)
                    ToolGroup(members, active)
                },
                visible = json["visible"] as Boolean,
                upperFraction = fraction,
            )
        }
    }
}
