from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.hmr_direction import HmrDirection
from ..models.hmr_message_type import HmrMessageType
from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.hmr_action import HmrAction
  from ..models.hmr_condition import HmrCondition





T = TypeVar("T", bound="HeaderRuleRequest")



@_attrs_define
class HeaderRuleRequest:
    """ A header rule, whole: a `PUT` replaces it.

        Attributes:
            name (str):
            actions (list[HmrAction]):
            priority (int | None | Unset): Lower runs first, 0 to 10,000. Default 100.
            enabled (bool | None | Unset): Default true.
            direction (HmrDirection | Unset): Direction when this rule applies.
            message_type (HmrMessageType | Unset): Which message types this rule applies to.
            methods (list[str] | Unset):
            conditions (list[HmrCondition] | Unset):
     """

    name: str
    actions: list[HmrAction]
    priority: int | None | Unset = UNSET
    enabled: bool | None | Unset = UNSET
    direction: HmrDirection | Unset = UNSET
    message_type: HmrMessageType | Unset = UNSET
    methods: list[str] | Unset = UNSET
    conditions: list[HmrCondition] | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        from ..models.hmr_action import HmrAction # noqa: PLC0415
        from ..models.hmr_condition import HmrCondition # noqa: PLC0415
        name = self.name

        actions = []
        for actions_item_data in self.actions:
            actions_item = actions_item_data.to_dict()
            actions.append(actions_item)



        priority: int | None | Unset
        if isinstance(self.priority, Unset):
            priority = UNSET
        else:
            priority = self.priority

        enabled: bool | None | Unset
        if isinstance(self.enabled, Unset):
            enabled = UNSET
        else:
            enabled = self.enabled

        direction: str | Unset = UNSET
        if not isinstance(self.direction, Unset):
            direction = self.direction.value


        message_type: str | Unset = UNSET
        if not isinstance(self.message_type, Unset):
            message_type = self.message_type.value


        methods: list[str] | Unset = UNSET
        if not isinstance(self.methods, Unset):
            methods = self.methods



        conditions: list[dict[str, Any]] | Unset = UNSET
        if not isinstance(self.conditions, Unset):
            conditions = []
            for conditions_item_data in self.conditions:
                conditions_item = conditions_item_data.to_dict()
                conditions.append(conditions_item)




        field_dict: dict[str, Any] = {}

        field_dict.update({
            "name": name,
            "actions": actions,
        })
        if priority is not UNSET:
            field_dict["priority"] = priority
        if enabled is not UNSET:
            field_dict["enabled"] = enabled
        if direction is not UNSET:
            field_dict["direction"] = direction
        if message_type is not UNSET:
            field_dict["message_type"] = message_type
        if methods is not UNSET:
            field_dict["methods"] = methods
        if conditions is not UNSET:
            field_dict["conditions"] = conditions

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.hmr_action import HmrAction # noqa: PLC0415
        from ..models.hmr_condition import HmrCondition # noqa: PLC0415
        d = dict(src_dict)
        name = d.pop("name")

        actions = []
        _actions = d.pop("actions")
        for actions_item_data in (_actions):
            actions_item = HmrAction.from_dict(actions_item_data)



            actions.append(actions_item)


        def _parse_priority(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        priority = _parse_priority(d.pop("priority", UNSET))


        def _parse_enabled(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        enabled = _parse_enabled(d.pop("enabled", UNSET))


        _direction = d.pop("direction", UNSET)
        direction: HmrDirection | Unset
        if isinstance(_direction,  Unset):
            direction = UNSET
        else:
            direction = HmrDirection(_direction)




        _message_type = d.pop("message_type", UNSET)
        message_type: HmrMessageType | Unset
        if isinstance(_message_type,  Unset):
            message_type = UNSET
        else:
            message_type = HmrMessageType(_message_type)




        methods = cast(list[str], d.pop("methods", UNSET))


        _conditions = d.pop("conditions", UNSET)
        conditions: list[HmrCondition] | Unset = UNSET
        if _conditions is not UNSET:
            conditions = []
            for conditions_item_data in _conditions:
                conditions_item = HmrCondition.from_dict(conditions_item_data)



                conditions.append(conditions_item)


        header_rule_request = cls(
            name=name,
            actions=actions,
            priority=priority,
            enabled=enabled,
            direction=direction,
            message_type=message_type,
            methods=methods,
            conditions=conditions,
        )

        return header_rule_request

