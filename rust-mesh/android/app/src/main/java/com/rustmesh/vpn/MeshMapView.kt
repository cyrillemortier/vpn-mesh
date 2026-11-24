package com.rustmesh.vpn

import android.content.Context
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.DashPathEffect
import android.graphics.Paint
import android.graphics.Typeface
import android.view.MotionEvent
import android.view.View
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.ln
import kotlin.math.min
import kotlin.math.sin

/**
 * Carte du mesh : ce nœud au centre, les pairs en cercle autour. Les arêtes sont colorées selon
 * le chemin (LAN vert, Internet direct bleu, sans handshake récent gris pointillé), leur
 * épaisseur suit le débit. Le Status ne donne pas les liens entre autres pairs : carte en étoile.
 */
class MeshMapView(ctx: Context) : View(ctx) {
    private var snap: TrafficSnapshot? = null
    var selectedId: String? = null
    var onSelect: ((PeerSample?) -> Unit)? = null

    private val d = resources.displayMetrics.density
    private val night = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
        Configuration.UI_MODE_NIGHT_YES
    private val fg = if (night) 0xFFEEEEEE.toInt() else 0xFF212121.toInt()
    private val sub = if (night) 0xFFB0B0B0.toInt() else 0xFF616161.toInt()
    private val bg = if (night) 0xFF1E1E1E.toInt() else 0xFFF5F5F5.toInt()
    private val cLan = if (night) 0xFF66BB6A.toInt() else 0xFF2E7D32.toInt()
    private val cDirect = if (night) 0xFF64B5F6.toInt() else 0xFF1565C0.toInt()
    private val cSelf = if (night) 0xFFBA68C8.toInt() else 0xFF6A1B9A.toInt()
    private val cDown = if (night) 0xFF757575.toInt() else 0xFF9E9E9E.toInt()

    private val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private val ring = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeWidth = 3 * d }
    private val name = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = 13 * d; typeface = Typeface.DEFAULT_BOLD; textAlign = Paint.Align.CENTER; color = fg
    }
    private val small = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = 11 * d; textAlign = Paint.Align.CENTER; color = sub
    }

    private class Spot(val peer: PeerSample, val x: Float, val y: Float)
    private var spots: List<Spot> = emptyList()
    private var cx = 0f
    private var cy = 0f

    fun setData(s: TrafficSnapshot) {
        snap = s
        invalidate()
    }

    private fun colorOf(p: PathKind) = when (p) {
        PathKind.LAN -> cLan
        PathKind.DIRECT -> cDirect
        else -> cDown
    }

    override fun onMeasure(wSpec: Int, hSpec: Int) {
        val w = MeasureSpec.getSize(wSpec)
        val h = min(w, (400 * d).toInt()).coerceAtLeast((300 * d).toInt())
        setMeasuredDimension(w, h)
    }

    override fun onDraw(c: Canvas) {
        c.drawColor(bg)
        val s = snap ?: return
        cx = width / 2f
        cy = height / 2f
        val radius = min(width, height) / 2f - 62 * d
        val n = s.peers.size
        val list = ArrayList<Spot>()
        s.peers.forEachIndexed { i, p ->
            val a = -PI / 2 + 2 * PI * i / maxOf(n, 1)
            list.add(Spot(p, cx + (radius * cos(a)).toFloat(), cy + (radius * sin(a)).toFloat()))
        }
        spots = list
        for (sp in list) {
            val path = sp.peer.path
            val bps = sp.peer.upBps + sp.peer.downBps
            edge.color = colorOf(path)
            edge.strokeWidth = (1.5f + (if (bps > 1) (ln(bps / 1000 + 1.0) * 1.2).toFloat() else 0f)).coerceAtMost(9f) * d
            edge.pathEffect = if (path == PathKind.DOWN || path == PathKind.NONE) DashPathEffect(floatArrayOf(8 * d, 6 * d), 0f) else null
            c.drawLine(cx, cy, sp.x, sp.y, edge)
            if (bps >= 1000) {
                small.color = colorOf(path)
                small.textAlign = Paint.Align.LEFT
                c.drawText(Format.rate(bps), (cx + sp.x) / 2 + 8 * d, (cy + sp.y) / 2, small)
                small.textAlign = Paint.Align.CENTER
                small.color = sub
            }
        }
        // ce nœud
        fill.color = cSelf
        c.drawCircle(cx, cy, 22 * d, fill)
        c.drawText(s.nodeName.ifEmpty { "Moi" }, cx, cy + 40 * d, name)
        c.drawText(s.meshIp, cx, cy + 54 * d, small)
        for (sp in list) {
            val p = sp.peer
            fill.color = colorOf(p.path)
            c.drawCircle(sp.x, sp.y, 16 * d, fill)
            if (p.nodeId == selectedId) {
                ring.color = fg
                c.drawCircle(sp.x, sp.y, 21 * d, ring)
            }
            val above = sp.y < cy - 4 * d
            val y0 = if (above) sp.y - 40 * d else sp.y + 32 * d
            c.drawText(p.name, sp.x, y0, name)
            val l2 = p.meshIp + (p.rttMs?.let { " · $it ms" } ?: "")
            c.drawText(l2, sp.x, y0 + 14 * d, small)
        }
        if (n == 0) c.drawText("Aucun pair", cx, cy + 90 * d, small)
    }

    override fun onTouchEvent(e: MotionEvent): Boolean {
        // Ne capte le geste que s'il démarre sur un nœud : le reste fait défiler la page.
        if (e.action == MotionEvent.ACTION_DOWN) {
            return spots.any { hypot(it.x - e.x, it.y - e.y) < 34 * d } || hypot(cx - e.x, cy - e.y) < 34 * d
        }
        if (e.action == MotionEvent.ACTION_UP) {
            val hit = spots.minByOrNull { hypot(it.x - e.x, it.y - e.y) }
                ?.takeIf { hypot(it.x - e.x, it.y - e.y) < 34 * d }
            selectedId = hit?.peer?.nodeId
            invalidate()
            if (hit != null) {
                performClick()
                onSelect?.invoke(hit.peer)
            } else if (hypot(cx - e.x, cy - e.y) < 34 * d) {
                selectedId = null
                onSelect?.invoke(null)
            }
        }
        return true
    }

    override fun performClick(): Boolean = super.performClick()
}
