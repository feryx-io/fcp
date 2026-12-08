from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.hmr_direction import HmrDirection
from ..models.hmr_message_type import HmrMessageType
from typing import cast
import datetime

if TYPE_CHECKING:
  from ..models.hmr_action import HmrAction
  from ..models.hmr_condition import HmrCondition





T = TypeVar("T", bound="PageHeaderRuleResponseDataItem")



@_attrs_define
class PageHeaderRuleResponseDataItem:
    """ A header rule as the API shows it: the rule, the trunks that name it.

        Attributes:
            id (str):
            name (str):
            priority (int): Lower runs first.
            enabled (bool):
            direction (HmrDirection): Direction when this rule applies.
            message_type (HmrMessageType): Which message types this rule applies to.
            methods (list[str]): SIP methods it applies to; empty is every one.
            conditions (list[HmrCondition]): All must match for the rule to fire.
            actions (list[HmrAction]): Run in order when it fires.
            trunks (list[str]): The stored trunks (any tenant's or the platform's) that name it.
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
     """

    id: str
    name: str
    priority: int
    enabled: bool
    direction: HmrDirection
    message_type: HmrMessageType
    methods: list[str]
    conditions: list[HmrCondition]
    actions: list[HmrAction]
    trunks: list[str]
    created_at: datetime.datetime
    updated_at: datetime.datetime
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.hmr_action import HmrAction # noqa: PLC0415
        from ..models.hmr_condition import HmrCondition # noqa: PLC0415
        id = self.id

        name = self.name

        priority = self.priority

        enabled = self.enabled

        direction = self.direction.value

        message_type = self.message_type.value

        methods = self.methods



        conditions = []
        for conditions_item_data in self.conditions:
            conditions_item = conditions_item_data.to_dict()
            conditions.append(conditions_item)



        actions = []
        for actions_item_data in self.actions:
            actions_item = actions_item_data.to_dict()
            actions.append(actions_item)



        trunks = self.trunks



        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "name": name,
            "priority": priority,
            "enabled": enabled,
            "direction": direction,
            "message_type": message_type,
            "methods": methods,
            "conditions": conditions,
            "actions": actions,
            "trunks": trunks,
            "created_at": created_at,
            "updated_at": updated_at,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.hmr_action import HmrAction # noqa: PLC0415
        from ..models.hmr_condition import HmrCondition # noqa: PLC0415
        d = dict(src_dict)
        id = d.pop("id")

        name = d.pop("name")

        priority = d.pop("priority")

        enabled = d.pop("enabled")

        direction = HmrDirection(d.pop("direction"))




        message_type = HmrMessageType(d.pop("message_type"))




        methods = cast(list[str], d.pop("methods"))


        conditions = []
        _conditions = d.pop("conditions")
        for conditions_item_data in (_conditions):
            conditions_item = HmrCondition.from_dict(conditions_item_data)



            conditions.append(conditions_item)


        actions = []
        _actions = d.pop("actions")
        for actions_item_data in (_actions):
            actions_item = HmrAction.from_dict(actions_item_data)



            actions.append(actions_item)


        trunks = cast(list[str], d.pop("trunks"))


        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        page_header_rule_response_data_item = cls(
            id=id,
            name=name,
            priority=priority,
            enabled=enabled,
            direction=direction,
            message_type=message_type,
            methods=methods,
            conditions=conditions,
            actions=actions,
            trunks=trunks,
            created_at=created_at,
            updated_at=updated_at,
        )


        page_header_rule_response_data_item.additional_properties = d
        return page_header_rule_response_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
