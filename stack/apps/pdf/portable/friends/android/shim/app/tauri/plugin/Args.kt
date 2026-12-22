// What Tauri's Jackson mapper does for Friends' commands (tauri 2.12.5: fields of any visibility, unknown keys ignored,
// null refused for a primitive), by reflection over the @InvokeArg class's fields: strings, numbers, booleans, lists,
// maps, nested argument classes and channels ("__CHANNEL__:<id>"). A key the JSON lacks leaves the field's default, so
// a `lateinit` field stays unset, as with Jackson. Release builds keep these classes' fields and generic signatures
// (friends/android/consumer-rules.pro).

package app.tauri.plugin

import org.json.JSONArray
import org.json.JSONObject
import java.lang.reflect.Modifier
import java.lang.reflect.ParameterizedType
import java.lang.reflect.Type
import java.lang.reflect.WildcardType

internal object Args {
    fun <T> parse(json: String, cls: Class<T>, channel: (Long) -> Channel): T {
        val obj = if (json.isBlank() || json == "null") JSONObject() else JSONObject(json)
        return bind(cls, obj, channel)
    }

    private fun <T> bind(cls: Class<T>, obj: JSONObject, channel: (Long) -> Channel): T {
        val constructor = cls.getDeclaredConstructor()
        constructor.isAccessible = true
        val instance = constructor.newInstance()
        var current: Class<*>? = cls
        while (current != null && current != Any::class.java) {
            for (field in current.declaredFields) {
                if (Modifier.isStatic(field.modifiers) || field.isSynthetic || !obj.has(field.name)) continue
                val value = convert(obj.opt(field.name), field.genericType, channel)
                if (value == null && field.type.isPrimitive) {
                    throw IllegalArgumentException("${cls.simpleName}.${field.name} cannot be null")
                }
                field.isAccessible = true
                field.set(instance, value)
            }
            current = current.superclass
        }
        return instance
    }

    /** Kotlin's `List<List<String>>` is `List<? extends List<String>>` to reflection. */
    private fun resolved(type: Type): Type = if (type is WildcardType) type.upperBounds[0] else type

    private fun argument(type: Type, index: Int): Type =
        resolved((type as? ParameterizedType)?.actualTypeArguments?.getOrNull(index) ?: Any::class.java)

    private fun convert(raw: Any?, type: Type, channel: (Long) -> Channel): Any? {
        if (raw == null || raw == JSONObject.NULL) return null
        val cls = when (val t = resolved(type)) {
            is ParameterizedType -> t.rawType as Class<*>
            is Class<*> -> t
            else -> return raw
        }
        return when {
            cls == String::class.java -> raw as? String ?: raw.toString()
            cls == Int::class.javaPrimitiveType || cls == Int::class.javaObjectType -> (raw as Number).toInt()
            cls == Long::class.javaPrimitiveType || cls == Long::class.javaObjectType -> (raw as Number).toLong()
            cls == Double::class.javaPrimitiveType || cls == Double::class.javaObjectType -> (raw as Number).toDouble()
            cls == Float::class.javaPrimitiveType || cls == Float::class.javaObjectType -> (raw as Number).toFloat()
            cls == Boolean::class.javaPrimitiveType || cls == Boolean::class.javaObjectType -> raw as Boolean
            cls == Channel::class.java -> {
                val text = raw as String
                val id = text.removePrefix(CHANNEL_PREFIX).toLongOrNull()
                    ?: throw IllegalArgumentException("unexpected channel value $text")
                channel(id)
            }
            cls == JSObject::class.java -> JSObject.fromJSONObject(raw as JSONObject)
            cls == JSArray::class.java -> JSArray((raw as JSONArray).toString())
            List::class.java.isAssignableFrom(cls) -> {
                val array = raw as JSONArray
                val item = argument(type, 0)
                List(array.length()) { convert(array.opt(it), item, channel) }
            }
            Map::class.java.isAssignableFrom(cls) -> {
                val obj = raw as JSONObject
                val value = argument(type, 1)
                obj.keys().asSequence().associateWith { convert(obj.opt(it), value, channel) }
            }
            cls == Any::class.java -> raw
            else -> bind(cls, raw as JSONObject, channel)
        }
    }
}
